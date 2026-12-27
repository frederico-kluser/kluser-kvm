# Contrato para agentes de código

Vale para qualquer agente que trabalhe neste repositório.

<!-- oss:merge-policy:begin -->
## Política de integração: merge, nunca rebase

A integração é **merge**; rebase é proibido. Merge commit e squash merge são
merges — rebase não é.

- **Sincronizar a ramificação**: `git fetch origin && git merge origin/main` (ou
  `git pull`, que faz merge). **Nunca** `git rebase`, `git pull --rebase` nem
  `git rebase origin/main`.
- **Integrar o PR**: `gh pr merge --squash --delete-branch` no cofre (`main` é
  squash-only por ruleset; squash é merge e mantém o histórico linear). Onde o
  ruleset permitir, `gh pr merge --merge` também é merge; **rebase-merge nunca**.
- **PR desatualizado**: `gh pr update-branch` (merge) ou merge de `origin/main` na
  ramificação; depois `gh pr checks --watch`. Sem rebase e sem force-push.
- **Configuração imposta**: `oss-enforce.sh` deteta rebase no projeto
  (`pull.rebase`, `branch.*.rebase`, `allow_rebase_merge`, `allowed_merge_methods`)
  e corrige — `[CONFIGURADO]` — sem perguntar. Diagnóstico dedicado:
  `oss-merge-policy.sh check` (na instalação da skill).
<!-- oss:merge-policy:end -->

## Fluxo

1. Nunca escreva direto em `main`. Ramo `<tipo>/<assunto>`, pull request com título em Conventional
   Commits (até 72 caracteres), verificações verdes, squash merge.
2. Tipos aceitos: `feat fix docs style refactor perf test build ci revert hotfix release`, mais
   `chore` em commits. O servidor recusa outros nomes de ramo.
3. A versão e o `CHANGELOG.md` são calculados a partir dos commits. Não edite à mão.
4. Actions fixadas por SHA, `permissions` mínimas e `timeout-minutes` em todo job. O job `build`
   agrega os demais e é o exigido pela regra de `main`.
5. Nenhum segredo no código ou no histórico, nem dados de quem desenvolve: domínios, endereços,
   nomes de máquina e caminhos pessoais ficam fora. Use `kvm.example.com` em exemplos.

## O que nunca pode mudar por conveniência

- A tecla de saída é decidida no computador que controla, antes de serializar, sem rede, interface ou
  fila no caminho.
- Encerrar sempre vence ativar. Nada retoma sozinho.
- Quem recebe solta somente o que ele mesmo pressionou, inclusive sem mensagem final.
- Nada é capturado, mostrado ou anunciado sem ação explícita da pessoa.
- Registros contêm só contagens e percentis.
- O núcleo não usa `unsafe` nem importa interface, rede, codecs ou adaptadores.
- Algo não verificado em um sistema real é descrito como não verificado, em `docs/estado.md`.

## Verificar

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check
```

Ensaios que tocam teclado, mouse ou tela reais são separados, com prazo curto e a janela de
`apps/lab-window`. Nunca os rode por padrão em uma máquina em uso.
