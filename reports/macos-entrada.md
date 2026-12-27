# Entrada no macOS: evidências

O que o adaptador `kkvm-platform-macos` faz, com o que foi comprovado e o que não foi.

## Onde foi testado

| Ambiente | Versão | O que vale |
| --- | --- | --- |
| Mac mini M1, sessão real | macOS 27.2 (26B123) | Comportamento. Havia outros trabalhos pesados rodando: tempos não valem como desempenho. |
| Runner `macos-26` do GitHub | macOS 26.7.3, SIP desligado | Comportamento em máquina virtual descartável, com entrada simulada. |

## Permissão nova do macOS 27.3: NÃO VERIFICADO

Nenhum dos dois ambientes tem essa permissão. **Nada desta seção foi visto funcionando no macOS
27.3 ou superior.** A versão real mais nova testada foi a 27.2.

O que a Apple documenta:

- O 27.3 separou o ajuste "Controle do Dispositivo e Acesso a Dados" em dois: "Ignorar a Proteção do
  Sistema e dos Apps" (*System & App Protection Override*) e "Acessibilidade". Permissões dadas antes
  continuam valendo ([anúncio](https://developer.apple.com/news/?id=oqng0zjk),
  [notas da versão](https://developer.apple.com/documentation/macos-release-notes/macos-27_3-release-notes)).
- Dentro do primeiro, a pessoa limita o acesso com "Escolher Apps" ou libera tudo com "Ignorar
  Proteções do Sistema" (*Bypass System Protections*). A Apple cita entre os efeitos do acesso total
  capturar cada pressionamento de tecla ([suporte](https://support.apple.com/pt-br/149699)).

O que só tem relato de desenvolvedores, sem confirmação da Apple:

- Com "Escolher Apps", `AXIsProcessTrusted` responderia que sim e o tap seria criado, mas não
  receberia nenhum evento ([fórum](https://developer.apple.com/forums/thread/863041)).
- O SDK 27.3 teria uma opção nova em `AXIsProcessTrustedWithOptions` para distinguir os dois casos
  ([fórum](https://developer.apple.com/forums/thread/860768)). Não achamos a página dela na referência
  da Apple, e o SDK usado aqui é o 27.0. **O adaptador não usa essa opção.**

O que o adaptador faz:

- No 27.3 ou superior, quando o sistema diz que há Acessibilidade, o diagnóstico de controlar e de
  receber responde `Unverified`, nunca `Granted`, e mostra onde conferir a permissão.
- O aviso foi comprovado só com respostas simuladas, nos três sistemas:
  `cargo test -p kkvm-platform-macos --lib diagnosis`.
- Abaixo do 27.3 nada muda. No Mac mini com 27.2, `cargo run -p kkvm-platform-macos --example
  diagnostico` respondeu `Granted` para controlar e receber, sem aviso.

Como verificar, em um Mac com 27.3 ou superior em que o programa nunca teve permissão:

1. Rode `cargo run -p kkvm-platform-macos --example diagnostico`. Esperado: `NotRequested`.
2. Em Ajustes do Sistema > Privacidade e Segurança > Ignorar a Proteção do Sistema e dos Apps,
   adicione o programa com "Escolher Apps". Rode de novo. Esperado: `Unverified` com o aviso.
3. Faça o ensaio da tecla de saída. Anote se as teclas chegam.
4. Remova o programa da lista e adicione com "Ignorar Proteções do Sistema". Repita o ensaio.
   Esperado: `Unverified` com o aviso, e agora todas as teclas chegando.
5. Remova a permissão ao terminar.
