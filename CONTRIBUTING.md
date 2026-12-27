# Como contribuir

Obrigado por querer ajudar. Ao participar, você concorda com o
[código de conduta](CODE_OF_CONDUCT.md).

## Antes de escrever código

- Abra uma issue para mudanças de comportamento, de protocolo ou de permissão. Correções pequenas
  podem ir direto para um pull request.
- Vulnerabilidades não vão para issue pública. Siga o [`SECURITY.md`](SECURITY.md).

## Ambiente

```bash
rustup toolchain install           # versão de rust-toolchain.toml
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Os testes não pedem permissão de teclado, não abrem captura de tela e não dependem da sua rede. Os
ensaios com dispositivos reais são separados, sempre explícitos, e usam a janela de
`apps/lab-window` com entrada sintética.

## Regras do código

- Identificadores em inglês; comentários, documentação e textos de interface em português do Brasil.
- O núcleo (`wire`, `session`, `input-flow`, `input-map`, `guard`, `receiver`, `platform`) não usa
  `unsafe` e não importa interface, rede, codecs nem adaptadores de sistema.
- `unsafe` só nas bordas, com `// SAFETY:` explicando por que é válido.
- Nada de registrar teclas, trajetórias, quadros, endereços, SDP, chaves ou cookies. Só contagens e
  percentis.
- Toda correção de defeito vem com um teste que falharia sem ela.
- Um caminho não verificado em hardware é descrito como não verificado.

## Pull requests

- Ramo `<tipo>/<assunto>`, com tipo entre `feat fix docs style refactor perf test build ci revert
  hotfix release`. Outros nomes são recusados pelo servidor.
- Título no formato [Conventional Commits](https://www.conventionalcommits.org/), com até 72
  caracteres. Ele vira a mensagem do squash.
- Sincronize com `git merge origin/main`. Não use rebase nem force-push.
- A versão e o changelog são calculados a partir dos commits. Não os edite à mão.
