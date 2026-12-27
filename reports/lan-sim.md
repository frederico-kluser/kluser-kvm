# Rede local simulada: cem sessões

O programa inteiro em um só computador, com teclado e mouse simulados. **Não mede desempenho** e não prova
nada sobre teclado, mouse, tela ou rede de verdade.

## O que roda

Três computadores, “Mesa”, “Sala” e “Visita”. Cada um é um processo com as telas do aplicativo e o motor de
verdade, e abre um processo separado para a entrada. Um quarto processo faz o papel das pessoas: lê o que está
escrito nas telas e aperta os botões pelo nome.

São reais: as telas, a descoberta, o endereço digitado, o pareamento pelos números, a negociação assinada, a
conexão cifrada por UDP, os processos de entrada e a troca de mensagens entre eles. São simulados: o teclado, o
mouse e os aplicativos que recebem as teclas. A rede é a interna do computador, em `127.0.0.1`, e nenhum serviço
externo participa.

## Resultado

Execução 52056960001 do CI, em Linux, 578 s. O GitHub apaga o registro depois de alguns meses.

| Como terminou | Sessões | Descidas e subidas conferidas |
|---|---:|---:|
| tecla de saída | 60 | 72.042 |
| tecla de saída no meio de um arraste | 10 | 12.024 |
| botão de quem recebe | 10 | 12.006 |
| queda da rede com uma tecla pressionada | 10 | 12.022 |
| pedido recusado | 10 | 0 |
| **Total** | **100** | **108.094** |

Depois de cada sessão, o ensaio compara o que os aplicativos de quem recebe viram com o que foi feito em quem
controla. A lista tem de ser igual, item por item: nada perdido, repetido ou fora de ordem.

## Critérios

| Critério | Como é conferido |
|---|---|
| Os papéis se alternam em cem sessões seguidas | A cada duas sessões o par inverte os papéis, e a cada seis todos os pares passaram pelos dois. |
| Nenhuma permissão é reaproveitada | A autorização aparece em toda sessão, e “Imagem da tela” só quando foi pedida nela. |
| Nenhuma identidade errada | O nome de quem pede e de quem recebe é conferido nas duas telas, e o terceiro computador não vê o pedido. |
| Nenhum evento de outra sessão | A lista recebida é a desta sessão, gerada por uma semente própria. |
| Queda, recusa e saída durante um clique dão o estado esperado | As mensagens finais são conferidas nos dois lados. |
| Nenhum evento tardio em quem recebe | A lista é lida quando o processo de entrada termina, e nada pode ter ficado pressionado. |
| Nada age em quem controla | Os aplicativos dali só podem ver o ensaio da tecla de saída e o que foi solto depois da volta. |
| Modo por endereço | Metade das sessões procura na rede e metade digita o endereço. |
| Imagem recusada em separado | Em 60 sessões ela é pedida, e o controle segue sem ela. |

## Repetir

```bash
# dez sessões, em cerca de um minuto
cargo test --locked -p kkvm-lan-sim

# as cem, em cerca de dez minutos
KKVM_RELATORIO=cem.md cargo test --locked -p kkvm-lan-sim -- --ignored
```

O segundo comando grava a tabela no arquivo indicado. Nenhum dos dois toca no teclado, no mouse ou na tela do
computador em uso. O CI roda os dois em todo pull request.
