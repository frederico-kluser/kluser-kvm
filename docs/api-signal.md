# Sinalizador

Serviço pequeno que ajuda dois computadores **já pareados** a se encontrarem pela internet. A
implementação está em `apps/signal`, e os tipos do contrato em `crates/signal-api`, usados pelos dois
lados. O conteúdo das mensagens que ele entrega está em [`sinalizacao.md`](sinalizacao.md).

As pontas não confiam nele. Ele sabe quem está presente e quem fala com quem, e pode atrasar ou descartar.
Não consegue ler teclas ou imagem, que não passam por ali, nem alterar um envelope, que é assinado de ponta a
ponta.

## Rodar

Quem publica o serviço administra a lista de computadores. Não existe cadastro pela rede.
Para obter a chave pública de cada instalação, peça à pessoa que use **Internet → Copiar
chave pública**. Confira com ela a origem dos 64 dígitos hexadecimais pelo canal combinado
antes de permitir o par. Nunca peça a chave privada, arquivos do aplicativo ou códigos
de entrada.

```bash
kluser-kvm-signal registrar "<ficha ou chave>" --nome Mesa
kluser-kvm-signal registrar "<ficha ou chave>" --nome Notebook
kluser-kvm-signal permitir Mesa Notebook
kluser-kvm-signal servir --origem https://kvm.example.com
```

`revogar`, `listar` e `relay ligar|desligar` completam a administração. Uma mudança vale em até um segundo,
sem reiniciar, e uma revogação encerra as sessões em curso. `--ajuda` lista as opções.

- **Só loopback.** O serviço escuta em `127.0.0.1`, na porta 19445. Não há opção para outro endereço. Quem o
  leva à internet é um túnel, com HTTPS na borda. Veja `ops/roteiro-dominio.md`.
- **`--origem`** é o endereço que os computadores usam, e faz parte do que eles assinam ao entrar.
- **Relay** é opcional. O segredo da chave TURN vem de um arquivo com permissão 0600 ou da variável
  `KLUSER_KVM_TURN_CHAVE`, nunca da linha de comando. O arquivo é relido a cada uso, então trocar a chave não
  exige reiniciar. Veja [`custos.md`](custos.md).

## Formato

- Corpos em JSON. Chaves e sessões em hexadecimal minúsculo; envelopes, desafios e acessos em base64url sem
  preenchimento. Prazos em milissegundos.
- Todo corpo enviado e **toda resposta, inclusive erro**, têm o tipo
  `application/vnd.kluser-kvm.signal.v1+json`. Uma resposta sem esse tipo veio da borda (página de entrada,
  túnel fora do ar) e nunca é lida como negociação.
- Toda resposta traz `Cache-Control: no-store`.
- Nenhum identificador vai no caminho da URL, porque caminhos costumam ficar no registro da borda.
- Um campo desconhecido em um pedido é erro.

## Rotas

Todas, menos as duas primeiras, exigem `Authorization: Bearer <acesso>`.

| Rota | Pedido | Resposta |
|---|---|---|
| `POST /v1/challenge` | — | `challenge` |
| `POST /v1/login` | `envelope` | `token`, `valid_for_ms`, `instance` |
| `PUT /v1/presence` | `accepts`, `visible` | `visible_for_ms` |
| `GET /v1/peers` | — | `peers` |
| `POST /v1/messages` | `session`, `to`, `sequence`, `envelope` | — |
| `GET /v1/messages?after=<cursor>&wait_ms=<espera>` | — | `messages` com `cursor`, `session`, `from`, `envelope` |
| `POST /v1/lease` | `session` | `valid_for_ms`, `session_ends_in_ms` |
| `POST /v1/relay` | `session` | `stun`, `relay`, `relay_status` |
| `POST /v1/end` | `session` | — |

Não há rota para entrada, imagem, cadastro ou estatística.

### Entrar

O servidor manda 32 bytes aleatórios, que valem uma vez, por 30 s. A instalação assina, com a chave dela, a
versão do contrato, a **origem** que a pessoa configurou e o desafio, no domínio
`kluser-kvm/entrada-no-sinalizador/v1`. A origem dentro da assinatura impede que um servidor repasse a outro a
entrada de alguém.

O acesso vale 15 min, e um novo substitui o anterior. O servidor guarda só o resumo dele. Quem não está
registrado só descobre isso depois de provar que tem a chave.

O acesso prova quem é a **instalação**. Um cookie da borda não prova nada aqui, e os cabeçalhos que ela
acrescenta não são lidos.

### Presença

`accepts` é a lista de pares que esta instalação aceita, e substitui a anterior. `visible: true` abre a
visibilidade por 120 s, e `false` a fecha na hora. A renovação depende de outra ação da pessoa.

A vê B quando as três coisas valem: quem administra permitiu o par, cada um aceita o outro, e B está com a
visibilidade aberta. Tirar alguém de `accepts` encerra a sessão com ele.

### Mensagens

Quem convida escolhe um identificador de sessão aleatório de 16 bytes. A primeira mensagem abre a sessão e só
alcança um par visível. Depois, só os dois participantes escrevem nela.

- `sequence` começa em 1 e cresce de um em um, por lado e por sessão. Repetir a mesma mensagem com o mesmo
  número é aceito e não a entrega duas vezes.
- O servidor confere o tamanho e que a chave no envelope é a de quem está falando. A assinatura e o conteúdo são
  conferidos pelas pontas.
- `after` confirma tudo até aquele cursor. Sem confirmação, a mesma mensagem é entregue de novo. O cursor cresce
  sempre, nem sempre de um em um.
- A busca espera até 15 s por uma mensagem. Uma busca nova encerra a anterior.
- Um envelope que ninguém buscou é descartado em 120 s.

### Validade

A sessão continua enquanto **os dois** renovam. Cada renovação concede até 45 s, e a próxima deve vir em 15 s.
A primeira de um lado começa a contar para o outro também. Se um deles deixa vencer, ela acaba para os dois e
não volta: é preciso outro convite. Nada passa de 60 min, contados da primeira renovação.

Quem renova conta o prazo a partir de **antes** de enviar o pedido. Assim, a demora da rede nunca aumenta a
validade.

### Relay

`stun` vem sempre. `relay` só aparece se a sessão já foi respondida, com `urls`, `username`, `credential`,
`valid_for_ms` e os tetos `max_bits_per_second` e `max_packets_per_second`, que quem envia respeita. Cada
participante recebe a sua credencial, e pedir de novo devolve a mesma.

`relay_status` diz `ready`, `not-configured`, `disabled`, `over-quota` ou `unavailable`. **Falta de relay não é
erro**: a rota direta continua valendo. A credencial dura 75 min e não prolonga a sessão. Quando a sessão acaba,
o servidor pede ao provedor que a invalide.

## A porta de entrada na borda

Quem publica o serviço pode pôr na frente dele uma página que pede um código TOTP. O sinalizador não a conhece, e
ela não substitui a prova da instalação: com o cookie da borda e nada mais, ninguém vê pares, escreve ou renova.

O cliente (`crates/online`) só precisa saber como entregar o código. Isso é configuração, não segredo:

```json
{
  "origin": "https://kvm.example.com",
  "gate": {
    "path": "/entrar",
    "field": "codigo",
    "reason": { "cookie": "motivo", "reused": "repetido", "limited": "limite" }
  }
}
```

`gate` fica de fora quando não há porta. `reason` é opcional: diz em que cookie de vida curta a porta conta por que
recusou. Sem ele, todo código recusado aparece como errado.

- **O código** vai uma vez só, em um formulário, para o caminho configurado. Não é guardado nem reenviado. A semente
  que gera os códigos fica no aplicativo autenticador da pessoa e nunca é pedida.
- **O cookie** fica só na memória, separado por servidor, e some com o programa.
- **Dois computadores entram em janelas diferentes.** Uma porta costuma ter um só segredo e aceitar cada código uma
  vez. O segundo computador é avisado de que o código já foi usado e espera o próximo.
- **Nenhum desvio é seguido.** Para a própria origem, é a página de entrada. Para outra, é erro, e nada é enviado a ela.
- **A entrada pode vencer durante o uso.** O cliente encerra a operação com um erro próprio, e recusa qualquer código
  enquanto o modo online estiver ativo. É preciso voltar ao controle local antes de digitar.

| O que chega da borda | Erro | O que a pessoa faz |
|---|---|---|
| 401, desvio para a própria origem ou uma página no lugar da resposta | `CodeNeeded`, ou `EdgeExpired` durante o uso | Digita um código. Durante o uso, só depois de voltar ao controle local |
| Código recusado | `CodeRejected` | Digita o próximo. Se o relógio difere em 60 s ou mais, a mensagem diz quanto |
| Código repetido | `CodeReused` | Espera o próximo |
| Tentativas demais | `TooManyCodes` | Espera alguns minutos |
| 429 em qualquer outro pedido | `TooMany` | Espera um pouco |
| 403 | `EdgeRefused` | Espera, ou fala com quem administra |
| 404 ou 410 | `NotPublished` | Confere o endereço e se o serviço foi publicado |
| 5xx | `ServerDown` | Confere se o sinalizador está ligado |
| Desvio para outra origem | `Elsewhere` | Confere o endereço |
| Certificado recusado | `Certificate` | Confere o endereço, a data e a rede |

Uma falha passageira (sem rede, 5xx ou pedidos demais) é tentada de novo, com pausas crescentes e sorteadas. As
outras são devolvidas na hora.

## Recusas

O corpo é `{"error": "<motivo>"}`, às vezes com `retry_after_ms`.

| Código | Motivo | O que é |
|---|---|---|
| 400 | `malformed` | Fora do formato, ou envelope com a chave de outro. |
| 401 | `unauthenticated` | Sem acesso, ou acesso vencido, substituído ou retirado. |
| 401 | `bad-challenge` | Desafio vencido, usado ou desconhecido. |
| 403 | `wrong-origin` | A assinatura foi feita para outro endereço. |
| 403 | `not-registered` | A chave é de quem diz ser, e não está registrada. |
| 404 | `not-available` | Não existe, não é permitido ou não está presente. |
| 404, 405 | `unknown-route`, `wrong-method` | Rota ou método desconhecido. |
| 409 | `out-of-order` | Sequência ou cursor fora de ordem. |
| 413, 415 | `too-large`, `wrong-media-type` | Corpo grande demais ou de outro tipo. |
| 429 | `too-many` | Pedidos demais, ou caixa cheia. |
| 503 | `shutting-down` | O serviço está encerrando. |

`not-available` é a mesma resposta em todos os casos, de propósito: um terceiro não descobre se um computador
existe, se está presente ou se uma sessão está aberta.

## Limites

| Item | Limite |
|---|---|
| Computadores registrados e pares permitidos | 256 e 2.048 |
| Corpo de um pedido | 24 KiB |
| Envelope | 16 KiB |
| Pares em `accepts` | 256 |
| Pedidos por computador | 10 por segundo, com rajada de 40 |
| Entradas por computador | uma a cada 10 s, com rajada de 10 |
| Convites por computador | um a cada 5 s, com rajada de 10, e 4 abertos ao mesmo tempo |
| Pedidos sem acesso, somando todos | 20 por segundo, com rajada de 100 |
| Mensagens de cada lado em uma sessão | 8 |
| Mensagens à espera de um destinatário | 32 |
| Convite sem resposta | 120 s |
| Da primeira resposta à primeira renovação | 60 s |

## O que fica guardado

- **Em disco**, em uma pasta 0700 com arquivos 0600: o registro de quem administra (chaves, nomes, pares e a chave
  de ligar o relay) e a contagem de credenciais de relay pedidas no mês.
- **Em memória**: todo o resto. Reiniciar encerra as sessões e exige entrar de novo.
- **No registro do programa**: uma linha de contagens por minuto, quando algo muda. Não tem nome, chave, acesso,
  sessão, endereço nem conteúdo, e uma falha interna mostra só o lugar no código.

Se o registro ficar ilegível por mais de um segundo, ninguém mais é admitido até ele voltar.

## Verificação

- Regras, com o tempo controlado pelo teste: `apps/signal/tests/nucleo.rs`. Inclui desafio repetido ou vencido, o
  terceiro que recebe a mesma resposta para tudo, convite vencido, revogação, prazos, cotas e relay.
- Rotas: `apps/signal/tests/rotas.rs`. Inclui a lista fechada de rotas, cabeçalhos de borda que não valem como
  prova, esperas de até 15 s e o que fica em disco.
- Provedor de relay, contra um servidor falso: `apps/signal/tests/provedor.rs`.
- O programa de verdade: `apps/signal/tests/programa.rs`. Inclui a escuta só em loopback, os comandos, o reinício
  e segredos-sentinela procurados em tudo o que ele escreve e grava.

- O cliente, contra este servidor em loopback e uma réplica da porta de entrada: `crates/online/tests/borda.rs`
  (códigos, vencimento durante o uso, desvios, falhas da borda, certificado desconhecido) e
  `crates/online/tests/negociacao.rs` (do convite ao acordo, cancelamento em laço, quedas, reinício, revogação).

Os testes rodam em runners do GitHub com Linux, Windows e macOS. **Não verificado**: o serviço atrás de um túnel
real, uma porta de entrada e um certificado reais, o provedor de relay real e o início automático com o sistema.
