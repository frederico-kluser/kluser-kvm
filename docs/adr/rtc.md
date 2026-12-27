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

O que ela não tem, e assumimos: cliente TURN, consulta STUN e lista de interfaces.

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

## Segurança

- Os canais são combinados por fora. Um canal aberto pelo par, uma mensagem de texto ou maior que o
  limite encerram a conexão.
- O resumo do certificado DTLS viaja na descrição assinada pela identidade de cada instalação. Trocar o
  certificado no caminho impede a conexão, e um teste prova isso.
- Descrições com seção de áudio, ou de imagem sem autorização, são recusadas antes de chegar à pilha.

## Manutenção

- Licenças: MIT ou Apache-2.0 na pilha e licenças permissivas no AWS-LC. O CI recusa qualquer outra.
- As versões ficam fixas no `Cargo.lock`. Atualizar a pilha exige repetir a tabela acima e os testes de
  `crates/transport`.
- Se a str0m deixar de ser mantida, a troca fica contida em `crates/transport/src/link.rs`: nenhum outro
  crate conhece os tipos dela.

## Não verificado

Interoperação com navegadores, que não é objetivo, e comportamento em redes reais. Os relatórios de rede
real ficam em `reports/`.
