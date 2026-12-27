# Publicar o sinalizador em um domínio próprio, e desfazer

Serve para quem já tem um domínio com um **gerenciador de rotas** (um programa que liga nomes a portas locais por
um túnel) e uma **porta de entrada** com código TOTP na borda. O roteiro cria uma única rota,
`kvm.example.com` → `127.0.0.1:19445`, e a retira depois. Nada aqui muda a porta de entrada, o registro curinga nem
os outros serviços.

Os nomes são de exemplo. Os valores de verdade ficam em dois arquivos seus, fora do repositório.

## O que nunca se toca

- Rotas de emergência. Elas não são publicadas, alteradas nem consultadas, nem para teste. O verificador recusa
  qualquer proposta que use o nome ou a porta de uma delas.
- A raiz da zona, `www` e o registro curinga.
- A porta de entrada TOTP: a rota nova passa por ela como as outras. Não a dispense nem ponha senha no endereço.

## Preparar

1. Copie `fixtures/infra/politica.json` e `fixtures/infra/proposta.json` para uma pasta sua e troque os valores.

   | Campo da política | O que é |
   |---|---|
   | `zone`, `host`, `port` | O domínio, o nome exato e a porta local combinados. |
   | `machine`, `manager` | A máquina responsável, como o gerenciador a chama, e o próprio gerenciador. |
   | `note` | Texto que marca a rota como desta implantação. É ele que autoriza retirá-la depois. |
   | `persist` | Se o gerenciador mantém a rota após reiniciar, ou se outro serviço cuida disso. |
   | `reserved_hosts`, `reserved_ports` | O que pertence a outros serviços, mesmo desligados agora. |
   | `known_unregistered` | Rotas vivas que você sabe que não estão no registro. Qualquer outra é recusa. |
   | `emergency` | Nomes, portas e palavras de nota das rotas de emergência. |

   A proposta repete o que você vai pedir ao gerenciador: nome, destino, máquina, nota, e “não” para nomes adicionais,
   curinga, dispensa da porta de entrada e senha no endereço.

2. Na máquina responsável, confirme que o sinalizador escuta só em loopback. A resposta tem uma linha, com
   `127.0.0.1:19445`.

   ```bash
   lsof -nP -iTCP:19445 -sTCP:LISTEN   # macOS
   ss -ltn 'sport = :19445'            # Linux
   ```

3. Confirme no painel do provedor de DNS que a zona é sua e que o nome ainda não existe. O verificador compara a zona
   da política com a do inventário, mas não consulta a internet.

## Publicar

Use `bash` ou `zsh`, na raiz do repositório. O inventário pode conter senhas. Por isso ele fica em uma variável do
terminal: não vai para arquivo, para a tela nem para a lista de processos, porque `printf` é interno do shell.

```bash
regras=(--politica ~/kvm-dominio/politica.json --proposta ~/kvm-dominio/proposta.json)

antes="$(gerenciador list --json)"
printf '%s' "$antes" | python3 -I ops/preflight/verificar.py publicar "${regras[@]}"
```

Siga só com `APROVADO`. Um inventário vazio ou pela metade é recusado mesmo quando o gerenciador termina com sucesso:
descubra por que a consulta falhou, em vez de repetir até passar.

Publique **uma** rota, com os mesmos valores da proposta. Depois confira que só ela mudou:

```bash
depois="$(gerenciador list --json)"
printf '%s' "$depois" | python3 -I ops/preflight/verificar.py publicada "${regras[@]}" \
  --antes <(printf '%s' "$antes")
```

Por fim, em outro computador:

- abra `https://kvm.example.com` sem ter entrado. Precisa aparecer a página do código, não uma resposta do sinalizador;
- abra um serviço que já existia e confira que continua igual;
- entre pela aplicação.

Se `publicada` recusar, desfaça.

## Desfazer

```bash
antes="$(gerenciador list --json)"
printf '%s' "$antes" | python3 -I ops/preflight/verificar.py reverter "${regras[@]}"
```

`APROVADO` quer dizer que a rota com esse nome é a desta implantação: mesmo destino, mesma máquina e mesma nota. Com
qualquer outra resposta, não remova nada. Alguém pode ter reaproveitado o nome.

Remova só esse nome pelo gerenciador e confira:

```bash
depois="$(gerenciador list --json)"
printf '%s' "$depois" | python3 -I ops/preflight/verificar.py revertida "${regras[@]}" \
  --antes <(printf '%s' "$antes")
unset antes depois
```

Depois pare o sinalizador e desligue o início automático dele. A rede local continua funcionando sem o sinalizador.

## Diferenças entre os sistemas

| | macOS | Linux |
|---|---|---|
| Início automático | `launchd`, na sessão de uma conta sem privilégios | `systemd --user`, com `loginctl enable-linger` |
| Persistência da rota | Costuma ser do serviço que mantém o túnel: `persist: false` | Costuma ser do próprio gerenciador: `persist: true` |
| Curinga | Pertence a uma só máquina. Publicar a partir de outra não pode criá-lo nem movê-lo | Igual |

## O que o verificador não garante

Ele confia no que o gerenciador escreveu e na política que você preencheu. Não consulta DNS, não abre conexão e não sabe
se a porta de entrada está mesmo pedindo o código. Esses três pontos são as conferências manuais acima.

A saída dele pode ser colada em um relato: só tem frases fixas e contagens.

## Verificação

`python3 -m unittest discover -s ops/preflight` cobre:

- inventário válido, vazio, parcial, contraditório, de outra zona, com chave repetida e grande demais;
- nome ocupado, inclusive com maiúsculas e em outra máquina; porta ocupada, reservada e trocada; nota crítica;
- alias, curinga, destino fora de loopback, credencial no destino e registro de nomes divergente;
- retirada só da rota criada por esta implantação, e comparação de antes e depois com exatamente uma mudança;
- execução do programa com uma vigia que o derruba se ele abrir soquete, chamar outro programa ou gravar;
- saída feita só de frases fixas, com uma credencial fictícia em todos os inventários.

Rodado em macOS, com Python 3.9 e 3.14, e em runners do GitHub com Linux, Windows e macOS, por
`apps/signal/tests/preflight.rs`. Nenhuma rota real foi criada com este roteiro até aqui.
