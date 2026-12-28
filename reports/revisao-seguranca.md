# Revisão de segurança e privacidade com imagem e internet

## Escopo

Revisão de código e testes de regressão com dois motores, entrada e imagem sintéticas,
sinalizador HTTP local, réplica da porta de entrada e relay de ensaio. As conexões WebRTC
e as assinaturas usam o código do programa. Os ensaios rodam em loopback, em redes de uma VM
e em runners descartáveis. A [análise de ameaças](../docs/ameacas.md) descreve o que cada
participante pode observar.

## O que mudou

| Observação na revisão | Correção | Evidência |
|---|---|---|
| Erros de linha de comando podiam repetir uma opção arbitrária com seu conteúdo | Mensagens fixas para argumentos ausentes, inválidos ou repetidos | [Aplicativo](../apps/desktop/src/args.rs) e [sinalizador](../apps/signal/tests/programa.rs) |
| Uma troca de etapa podia deixar no campo um código ainda por enviar | O campo mascarado perde o histórico de desfazer. A saída da etapa limpa o valor mesmo sem clicar em sair | [Telas](../crates/ui/tests/telas/desenho.rs) |
| A cópia do código sem espaços ficava em uma cadeia comum | O campo, o comando e o valor normalizado usam memória limpa ao descartar | [Cliente](../crates/online/src/server.rs), [motor](../crates/engine/src/online.rs) |
| A formatação de depuração podia revelar endereço, prefixo de chave ou sessão | O perfil e os comandos omitem argumentos. A lista online e o envelope só informam quantidades | [Borda](../crates/online/tests/borda.rs), [sessão](../crates/engine/tests/motor/internet.rs) |
| Um pânico podia imprimir a mensagem e o caminho da compilação | A janela e o sinalizador contam a falha. Os auxiliares suprimem o conteúdo. O processo Linux de vídeo encerra ao falhar | [Aplicativo](../apps/desktop/src/main.rs), [entrada](../apps/agent/src/main.rs), [vídeo](../apps/imagem-linux/src/system/mod.rs), [servidor](../apps/signal/src/main.rs) |
| Escritas simultâneas da cota de relay podiam desfazer uma contagem mais recente | A gravação compara uso e mês sob a trava compartilhada | [Uso](../apps/signal/tests/uso.rs) |

O [cadastro manual](../docs/suporte-online.md) acrescentou uma cópia explícita
da chave pública para a área de transferência. O teste usa o mesmo leitor do
sinalizador para validar o resultado. Também verifica que abrir a tela não
copia a chave, que o bloqueio após controle remoto impede o clique e que o
diagnóstico não imprime o identificador. O histórico da área de transferência
está sob controle do sistema.

Os [dados permitidos](../docs/dados-permitidos.md) separam o diagnóstico solicitado dos
registros operacionais. O teste de sentinelas lê o que o servidor escreveu e os arquivos que
sobraram depois de duas instalações entrarem, trocarem mensagens e saírem. Nenhum coletor de
`tracing` das bibliotecas de rede é ativado pelos executáveis.

## Sessão ativa

- O convite e o aceite são distintos da visibilidade. Recusar um pedido de vídeo deixa o seletor
  fechado. Só uma ação de quem recebe libera a imagem. A tela sem atualização bloqueia os
  cliques dependentes de posição. Ver [testes de imagem](../crates/engine/tests/motor/imagem.rs).
- Com vídeo ativo e um modificador pressionado, a remoção da permissão do par no registro
  interrompeu o controle na primeira renovação recusada, antes de 20 s. O ensaio exige a soltura
  em B, o fechamento dos auxiliares de imagem e a devolução da entrada local. Reautorizar o par
  e enviar um aceite antigo depois do encerramento não reabriu a sessão.
- Um corte do servidor após a primeira renovação impediu entrada nas duas pontas em 44.733 ms
  no ensaio com relógio monotônico. O prazo é de 45 s. O motor desconta tempo de rede e reserva
  300 ms para executar o encerramento. A recusa explícita encerra ao chegar.
- Sem relay disponível no modo exclusivo, a sessão falha antes de uma oferta direta. Com a
  rota aberta, perder o relay devolve a entrada. Ver [internet](../crates/engine/tests/motor/internet.rs)
  e [recuperação](recuperacao.md). A [prova com as janelas do DEB](instalacao-final.md#controle-com-o-deb-e-o-sinalizador)
  exigiu o caminho por relay UDP e bloqueou os outros caminhos UDP na rede do controlador.
- O cliente recusa certificado desconhecido, redirecionamento externo e acesso só com o
  cookie da borda. Há ensaios separados para código reutilizado, sessão vencida e resposta
  tardia. As mensagens de entrada e imagem não passam pelo sinalizador.

## Repetir

```sh
cargo test --locked -p kkvm-online -p kkvm-signal -p kkvm-engine -p kkvm-ui -p kkvm-desktop
cargo test --locked -p kkvm-engine --test motor renova_apos_quinze -- --ignored --nocapture
cargo deny check
```

## Limites

A revisão foi interna. A limpeza de valores próprios não garante apagar cópias em bibliotecas
HTTP, no sistema de janelas, no driver ou na memória do sistema operacional. Um par autorizado
pode gravar o que recebe fora do aplicativo. Permanecem sem verificação física o isolamento
entre usuários em cada sistema, os dispositivos de entrada, as permissões de captura e a
operação de uma borda e de um relay contratados. Não houve implantação nem auditoria externa.
