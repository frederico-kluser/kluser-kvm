# Transporte entre as duas pontas

**Situação**: aceita. **Onde**: `crates/transport`, `crates/net`.

## Decisão

1. A pilha WebRTC é a [str0m](https://github.com/algesten/str0m) 0.26, em Rust, com DTLS 1.3 e a
   criptografia do AWS-LC. Ela não abre soquete, não lê relógio e não cria thread.
2. Os três canais de dados são criados sem ordem e sem retransmissão. A entrega confiável da via de
   entrada é nossa, em `crates/transport/src/arq.rs`.
3. A imagem usa uma trilha de vídeo da mesma conexão. Codificar e decodificar é trabalho do sistema de
   cada computador, fora da pilha.

## Por que esta pilha

| Opção | Por que não |
|---|---|
| libwebrtc compilada por nós | horas de compilação, dezenas de gigabytes por alvo e uma ponte C++ para manter. As threads e os soquetes são dela, então conter o tráfego dependeria de um provedor de rede em C++ |
| libwebrtc pronta, de terceiros | a mesma ponte, com binários que não compilamos |
| libdatachannel | imagem fica por nossa conta e continua havendo ponte C++ |
| webrtc-rs 0.21 | traz TURN e filtro de interfaces prontos. Tem tarefas próprias em segundo plano, e o TURN sobre TLS saiu na semana desta decisão |

O que pesou a favor da str0m:

- **Um só ponto de saída.** Todo datagrama passa por uma função nossa. É ali que a cerca da rede local
  confere origem e destino, sem depender de configuração da pilha.
- **Tempo virtual.** Uma sessão de minutos, com perda e reordenação, roda em milissegundos, e a mesma
  semente dá o mesmo resultado.
- **Nada para vazar.** Destruir uma conexão é soltar um valor. Não há thread, callback atrasado nem
  objeto vivo depois disso.

O que ela não tem, e assumimos: lista de interfaces, consulta STUN e cliente TURN. Os dois últimos estão em
[Pela internet](#pela-internet).

## Por que a entrega é nossa

O SCTP espera no mínimo 1 s para repetir uma mensagem que ficou sozinha na rede, e 3 s no começo da
conexão. São valores do padrão e a pilha não os expõe. Digitar é exatamente isso: mensagens pequenas e
espaçadas. A sessão, por outro lado, encerra com 500 ms sem progresso. Um único pacote perdido a
derrubaria.

Medido em tempo virtual, com 3 minutos de digitação sintética e pulsos de 100 ms por linha:

| Ida e volta | Perda | SCTP p95 | SCTP p99 | acima de 500 ms | nossa p95 | nossa p99 | nossa máx. |
|---|---|---|---|---|---|---|---|
| 1 ms | 1% | 0,5 ms | 79,5 ms | 15 | 0,5 ms | 10,5 ms | 10,5 ms |
| 1 ms | 3% | 123,5 ms | 834,5 ms | 133 | 0,5 ms | 10,5 ms | 20,5 ms |
| 1 ms | 10% | 2.040,5 ms | 3.199,5 ms | 1.069 | 10,5 ms | 20,5 ms | 110,5 ms |
| 40 a 60 ms | 1% | 29,9 ms | 169,9 ms | 15 | 29,6 ms | 30,0 ms | 40,0 ms |
| 40 a 60 ms | 3% | 187,7 ms | 922,1 ms | 141 | 29,8 ms | 37,7 ms | 97,5 ms |
| 40 a 60 ms | 10% | 1.269,9 ms | 3.020,9 ms | 1.116 | 37,5 ms | 88,6 ms | 327,1 ms |

Sem perda, as duas entregam igual. O custo da nossa é de 4 kB/s em rede local e 12 kB/s em rede longa.

Para repetir: `cargo run --release -p kkvm-transport --example perda 3`.

### Como funciona

- Oito bytes à frente de cada mensagem: número, cópia e próximo número esperado.
- Toda mensagem é confirmada na hora. A confirmação diz qual cópia chegou, então a ida e volta é medida
  sem ambiguidade, mesmo quando houve repetição.
- A primeira cópia extra sai em 10 ms. Depois, na espera estimada pela ida e volta, que dobra até 120 ms.
- 500 ms sem confirmação encerram a conexão. 256 mensagens pendentes também.
- Um lado só se declara aberto depois de ouvir o outro. Até lá, repete um aviso a cada 50 ms. Sem isso,
  perder a última mensagem da abertura derrubava a sessão: o primeiro lado a abrir cobrava resposta em
  500 ms, e o SCTP só repete a abertura depois de 3 s. Um ensaio perde cada datagrama da abertura, um por
  vez, e confere que isso só atrasa.

## Prioridade da entrada

A trilha usa o retorno de transporte TWCC da str0m. A cada 25 ms, a ponta que mostra a tela lê a
estimativa de banda, a perda do último segundo e a última ida e volta nova. O motor também acompanha os
pulsos da entrada. Eles continuam medindo o caminho enquanto o vídeo está parado.

O controlador em `crates/media/src/adaptation.rs` recebe instantes explícitos. Ele desconta uma margem
da estimativa e reserva parte da banda para o custo fixo da entrada. Um atraso isolado não determina a
qualidade. Uma fila súbita suspende os quadros e o reenvio. Uma perda de pelo menos 10% também
aciona o freio, pois uma fila curta pode descartar antes de o atraso aumentar. O período seguinte de
um segundo evita contar os mesmos descartes duas vezes. Depois de duas freadas próximas, o controlador
limita o crescimento da taxa e as sondas enquanto verifica a recuperação.

A referência é a menor ida e volta dos últimos 60 segundos. A imagem cede quando a menor
medida dos últimos 200 ms supera a referência por mais de 25 ms. Em caminhos curtos,
esse limite cai para uma ida e volta de referência mais 15 ms. O mesmo critério indica
quando a fila esvaziou.

Uma amostra com 120 ms adicionais, ou 95 ms adicionais durante 125 ms, aciona o freio.
Com uma estimativa abaixo de 5 Mbit/s, o controlador subtrai dos dois limites o que
sobrar de 25 ms depois de descontar a ida e volta de referência. Por exemplo, com
uma referência de 4 ms e uma estimativa de 4 Mbit/s, a imagem cede com mais de
19 ms de fila e freia acima de 99 ms de uma vez ou 74 ms sustentados. Caminhos
de 25 ms ou mais mantêm os prazos anteriores.

Uma exceção protege a entrada quando o vídeo já está em 720p30. Se a referência
é inferior a 10 ms e houve duas freadas com menos de cinco segundos de intervalo
nos últimos 20 segundos, uma resposta com mais de 50 ms adicionais basta para
frear outra vez. Nesse caso contam apenas respostas recebidas. O silêncio por
50 ms é normal entre relatórios de recepção.

Após frear, o controlador acompanha as novas respostas. Se a fila continua
diminuindo, ele não usa a latência elevada como nova referência. Só considera
uma mudança de caminho depois de 500 ms sem melhora significativa. A última
resposta de antes da freada pode ter sido medida antes de a fila se formar.

Na troca de rota, `limit_images` descarta medidas pendentes do caminho anterior. Aplica o teto da
nova rota à taxa inicial, à procura de banda e às estimativas que o motor recebe, mantendo a intenção
de pausa. O parâmetro de procura da str0m orienta as sondas. O limite de envio do relay continua
independente, inclusive para pacotes de controle. A tecla de saída não passa por essas decisões.

O [ensaio com relógio virtual](../../reports/congestionamento.md) compara os mesmos cenários com e
sem imagem. A referência de 30 ms se aplica ao acréscimo no p95 da entrada durante a parte estável
de cada fase. Os picos nas transições estão registrados separadamente.

## Pela internet

Uma sessão pela internet junta todos os caminhos antes de se apresentar ao par: os endereços das placas
físicas, o endereço visto de fora (STUN) e um endereço reservado em um relay (TURN). A descrição é assinada,
então nada entra nela depois. A pilha recebe os caminhos prontos e escolhe entre eles.

### Cliente TURN

A escolha é a [turn-client-proto](https://github.com/ystreet/turn-proto) 0.8, em Rust, sob MIT ou Apache-2.0.
Ela cuida das mensagens: assinatura, renovação, autorizações e canais. Como a str0m, não abre soquete, não lê
relógio e não cria thread. O resto é nosso, em `crates/net/src/relay.rs`: os soquetes, a ordem entre UDP, TCP e
TLS, o teto de envio, o relay que se cala e a devolução da reserva.

| Opção | Por que não |
|---|---|
| `turn`, da webrtc-rs | tem soquetes e tarefas próprias. Perderíamos o ponto único de saída, que é o que prova que o modo só relay não fala direto com o par |
| `rtc-turn`, da webrtc-rs | também não toca soquetes, mas traz a base de outra pilha WebRTC. Não foi ensaiada |
| `turn-client-rustls`, dos mesmos autores | já junta o TLS. Na versão 0.2.0, o que passa de 2 kB em uma leitura só é entregue quando chega outro pacote |
| escrever o nosso | o difícil só aparece depois de minutos: número de uso que vence, renovação e autorização que expira |

Dois cuidados com ela:

- Em TCP, o TURN completa cada pacote até um múltiplo de quatro bytes. Se esse enchimento chega depois do
  pacote, a versão 0.8.0 entrega o seguinte deslocado. Por isso quem separa as mensagens é o nosso leitor, em
  `relay/line.rs`, e ela recebe uma inteira por vez.
- Ela deixa 50 ms entre dois pedidos. A devolução da reserva não espera essa vez.

O TLS é o `rustls`, com o verificador de certificados de cada sistema. O nome conferido é o do endereço
`turns:`, e não há opção que desligue a conferência. Um ensaio usa uma autoridade própria, passada por
parâmetro ao lado das do sistema.

### Só relay

Três coisas separadas garantem que nada vai direto ao par, e cada uma basta sozinha:

1. não existe soquete que fale com ele: o único aberto está ligado ao relay;
2. a descrição leva só o endereço reservado, e os endereços do par que não são de relay são retirados antes de
   chegar à pilha;
3. a cerca recusa todo pacote que não saia do endereço reservado para um endereço de relay.

A primeira vale contra um erro nosso, e a segunda contra um par que insista. `tests/e2e/wan-sim` conta zero
pacotes entre os dois computadores, com um firewall de fora.

### Quando a rede muda

Não há reinício de ICE. Se a placa em uso some ou troca de endereço, a conexão termina, e outra depende de
confirmação nova. O mesmo vale para um relay que para de responder.

## Segurança

- Os canais são combinados por fora. Um canal aberto pelo par, uma mensagem de texto ou maior que o
  limite encerram a conexão.
- O resumo do certificado DTLS viaja na descrição assinada pela identidade de cada instalação. Trocar o
  certificado no caminho impede a conexão, e um teste prova isso.
- Descrições com seção de áudio, ou de imagem sem autorização, são recusadas antes de chegar à pilha.

## Manutenção

- Licenças: MIT ou Apache-2.0 na pilha e no cliente TURN, e licenças permissivas no AWS-LC. O CI recusa
  qualquer outra.
- As versões ficam fixas no `Cargo.lock`. Atualizar a pilha exige repetir a tabela acima e os testes de
  `crates/transport`.
- Se a str0m deixar de ser mantida, a troca fica contida em `crates/transport/src/link.rs`: nenhum outro
  crate conhece os tipos dela. O cliente TURN fica contido em `crates/net/src/relay.rs` e `stun.rs`.

## Não verificado

Interoperação com navegadores, que não é objetivo, e comportamento em redes reais. Os relatórios de rede
real ficam em `reports/`.
