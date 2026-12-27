# Entre duas redes simuladas

Em 27 de dezembro de 2026, uma VM descartável ARM64 executou o laboratório em um contêiner Ubuntu 26.04.
Cada computador, roteador e serviço ficou em um espaço de rede independente, dentro de uma rede sem saída.
A pilha WebRTC e o coturn trocaram pacotes de verdade. Nenhuma tecla do computador foi lida ou aplicada.
Os testes exercitaram o código de conexão de `feat/internet` junto com as mudanças em teste na camada
de vídeo. O CI repete o laboratório na revisão de cada PR em Linux x86_64.

## Como reproduzir

Em um Linux descartável, instale `iproute2`, `nftables`, `util-linux` e `coturn`. Use o Rust indicado em
`rust-toolchain.toml`. O privilégio serve para criar e isolar as redes do ensaio. O aplicativo dispensa isso.

```sh
cargo build --locked -p kkvm-wan-sim
sudo target/debug/kkvm-wan-sim --rodar
sudo target/debug/kkvm-wan-sim --renovar
```

## Conexão, recusa e perda da rota

Linux 6.8.0-117-generic, coturn 4.6.1, nftables v1.1.6 (Commodore Bullmoose #7). Um só computador: os tempos não têm a distância de uma rede de verdade.

| Cena | Esperado | Obtido | |
|---|---|---|---|
| dois NAT que preservam a porta | direta | direta | ok |
| a mesma rede local | direta, sem sair dela | direta, pelos endereços da rede local | ok |
| um NAT simétrico e outro não | relay UDP | relay UDP | ok |
| dois NAT simétricos | relay UDP | relay UDP | ok |
| dois NAT simétricos, e IPv6 | direta | direta, por IPv6 | ok |
| UDP barrado nas duas casas | relay TCP | relay TCP | ok |
| só a porta 443 aberta | relay TLS | relay TLS | ok |
| um lado barrado e o outro não | TLS de um lado, UDP do outro | TLS de um lado, UDP do outro | ok |
| dois NAT simétricos, sem relay | falha informada no prazo | “A conexão direta não funcionou, e o servidor não oferece um relay. Tente outra rede.” | ok |
| UDP e TCP barrados, sem relay | falha informada no prazo | “Esta rede barra a conexão direta, e o servidor não oferece um relay. Tente outra rede.” | ok |
| UDP e TCP barrados, com relay | falha informada no prazo | “O relay não respondeu. Um firewall pode estar barrando a saída: tente outra rede.” | ok |
| só relay, na mesma rede local | relay, e nenhum pacote entre os dois | relay UDP, zero pacotes entre os dois | ok |
| só relay, entre duas casas | relay, e nenhum pacote entre os dois | relay UDP, zero pacotes entre os dois | ok |
| só relay, por TCP | relay | Relay(Tcp) | ok |
| só relay, por TLS | relay | Relay(Tls) | ok |
| só um dos lados pede só relay | relay nos dois | relay nos dois | ok |
| credencial errada | direta, e o motivo guardado | direta, motivo: credencial | ok |
| credencial errada, só relay | recusa com o motivo | “O relay recusou a credencial. Peça a sessão de novo.” | ok |
| cota de uma reserva | direta, e o motivo guardado | direta, motivo no segundo lado: cota | ok |
| cota de uma reserva, com NAT simétrico | relay com uma reserva só | relay UDP, pela reserva do outro lado | ok |
| certificado de outro nome | direta, e o motivo guardado | direta, motivo: certificado | ok |
| certificado de outro nome, só relay | recusa com o motivo | “O certificado do relay não é de confiança. Esta rede pode estar interceptando a conexão: use outra.” | ok |
| servidor TURN morre, por UDP | termina e informa o motivo | os dois lados terminaram em 504 ms | ok |
| servidor TURN morre, por TCP | termina e informa o motivo | os dois lados terminaram em 501 ms | ok |
| servidor TURN some da rede | termina e informa o motivo | os dois lados terminaram em 504 ms | ok |
| a placa cai e volta, em caminho direto | termina em até 1 s, e nada volta | terminou em 223 ms; no outro lado, Stalled | ok |
| a placa cai e volta, por relay | termina em até 1 s, e nada volta | terminou em 38 ms; no outro lado, Stalled | ok |
| o endereço muda | termina em até 1 s, e nada volta | terminou em 294 ms; no outro lado, Stalled | ok |
| 5 sessões seguidas, direta, na mesma rede local | todas abrem, e nenhuma reserva fica para trás | todas abriram | ok |
| 5 sessões seguidas, direta, entre dois NAT | todas abrem, e nenhuma reserva fica para trás | todas abriram | ok |
| 5 sessões seguidas, relay por UDP | todas abrem, e nenhuma reserva fica para trás | todas abriram | ok |
| 5 sessões seguidas, relay por TCP | todas abrem, e nenhuma reserva fica para trás | todas abriram | ok |
| 5 sessões seguidas, relay por TLS | todas abrem, e nenhuma reserva fica para trás | todas abriram | ok |

| Rota | Sessões | Juntar os caminhos | Abrir | Ida e volta p50 | p95 | máx. |
|---|---:|---:|---:|---:|---:|---:|
| direta, na mesma rede local | 5 | 107 ms | 3 ms | 0.75 ms | 2.91 ms | 11.43 ms |
| direta, entre dois NAT | 5 | 86 ms | 749 ms | 0.21 ms | 0.84 ms | 4.48 ms |
| relay por UDP | 5 | 87 ms | 273 ms | 0.46 ms | 1.47 ms | 7.67 ms |
| relay por TCP | 5 | 88 ms | 274 ms | 0.63 ms | 1.55 ms | 8.22 ms |
| relay por TLS | 5 | 106 ms | 308 ms | 0.92 ms | 1.69 ms | 2.90 ms |

Juntar e abrir são medianas. O percentil 95 e o máximo da ida e volta são os da pior sessão.
A mediana de abertura direta entre dois NAT foi maior que a do caminho pelo relay nessa topologia.
O ensaio não isolou a causa. Quando só o relay é permitido, os contadores dos roteadores conferem
que nenhum pacote viajou diretamente entre os participantes.

## Renovação da reserva TURN

Linux 6.8.0-117-generic, coturn 4.6.1, nftables v1.1.6 (Commodore Bullmoose #7). Um só computador: os tempos não têm a distância de uma rede de verdade.

| Cena | Esperado | Obtido | |
|---|---|---|---|
| onze minutos por relay | nada vence no meio | relay UDP, 262438 mensagens da via das teclas, todas de volta e em ordem | ok |

O ensaio ultrapassa os dez minutos de uma reserva e verifica a entrega em ordem até o fim.
A autorização de sessão no sinalizador tem outro prazo e exige um ensaio próprio.
A contratação de um relay, duas operadoras independentes e as medições de distância continuam pendentes.
