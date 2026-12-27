# Custos do modo online

Na rede local não há custo nem serviço externo. Pela internet, quase tudo também é de graça: o
sinalizador roda em um computador seu e troca poucos bytes, e o STUN não é cobrado. O que pode custar é
o **relay** (TURN), usado quando os dois computadores não conseguem se ligar direto.

## Preço

Cloudflare Realtime TURN, conferido em 26 de dezembro de 2026 na [página de preços][precos] e no
[FAQ do TURN][faq]:

- US$ 0,05 por GB que a Cloudflare envia a quem usa o relay. O que ela recebe não é cobrado.
- Os primeiros 1.000 GB de cada mês são gratuitos. A franquia é **da conta** e dividida com o SFU do mesmo
  produto: outro projeto na mesma conta gasta da mesma franquia.
- O tráfego entre o relay e o outro computador não entra na conta. Uma imagem que vai de B para A é cobrada
  uma vez, na entrega a A, mesmo que os dois usem relay.

Confira a página antes de contar com estes números.

[precos]: https://developers.cloudflare.com/realtime/sfu/platform/pricing/
[faq]: https://developers.cloudflare.com/realtime/turn/faq/

## Estimativa

`GB por hora ≈ Mbit/s × 0,45`, em unidades decimais. O cabeçalho do relay acrescenta alguns pontos
percentuais.

| Perfil | Vazão suposta | GB/h | Horas dentro da franquia | US$/h depois dela |
|---|---|---|---|---|
| Só teclado e mouse, em movimento contínuo | 1 Mbit/s | 0,45 | 2.222 | 0,02 |
| Imagem 720p30 | 4 Mbit/s | 1,8 | 555 | 0,09 |
| Imagem 1080p30 | 8 Mbit/s | 3,6 | 277 | 0,18 |
| Imagem 1080p60 | 12 Mbit/s | 5,4 | 185 | 0,27 |
| Teto por sessão com relay | 20 Mbit/s | 9 | 111 | 0,45 |

As vazões são suposições de projeto. **Nenhuma foi medida ainda**: use o tráfego que o painel do provedor
mostra para corrigir a tabela.

## Limites que o sinalizador impõe

| Limite | Padrão | Opção |
|---|---|---|
| Credenciais por mês, somando todos | 200 | `--turn-por-mes` |
| Credenciais por computador, por dia | 20 | `--turn-por-dia` |
| Duração da sessão | 60 min | não muda |
| Validade da credencial | 75 min | não muda, e não prolonga a sessão |
| Vazão e pacotes informados aos dois lados | 20 Mbit/s e 4.000/s | não muda |

Cada sessão com relay usa duas credenciais, uma por participante. No padrão são, portanto, até 100 sessões
por mês. No pior caso, todas de uma hora e no teto de vazão, dão cerca de 950 GB: ainda dentro da franquia,
se nada mais na conta usar o serviço.

A cota conta pedidos ao provedor, inclusive os que falham, e sobrevive a um reinício. Ela limita quantas
credenciais existem, e não quantos bytes passam: o servidor não vê o tráfego. Quem respeita o teto de vazão é
o programa nas duas pontas. O provedor descarta pacotes acima de 50 a 100 Mbit/s ou de 5 a 10 mil pacotes por
segundo, por credencial.

## Aviso e regra para parar

1. Ao passar de **80% da cota do mês**, o sinalizador escreve um aviso no registro. `listar` mostra o uso a
   qualquer momento.
2. No painel do provedor, acompanhe os GB de Realtime no mês. Cadastre também um aviso de consumo, se a sua
   conta tiver: a documentação oferece avisos por uso a contas pagas conforme o consumo e não diz se o
   Realtime está entre os produtos cobertos. **Não verificado.**
3. Ao chegar a **800 GB no mês**, desligue novas emissões:

   ```bash
   kluser-kvm-signal relay desligar
   ```

   Vale em até um segundo. Conexões diretas e na rede local continuam. Sessões que já usam relay seguem até
   acabar, no máximo 60 min. `relay ligar` desfaz.
4. Para cortar também as sessões em curso, revogue a chave TURN no painel do provedor.

## Verificação

Cotas por dia e por mês, virada do mês, chave de desligar, falha do provedor e revogação estão em
`apps/signal/tests/nucleo.rs`, `rotas.rs` e `provedor.rs`, contra provedores falsos. Nenhuma credencial real
foi emitida e nenhum tráfego foi cobrado até aqui.
