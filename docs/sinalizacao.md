# Negociação de uma sessão

Contrato das mensagens que duas instalações pareadas trocam antes de abrir a conexão. A implementação
está em `crates/signaling-protocol`, a assinatura em [`adr/identidade.md`](adr/identidade.md) e os
vetores em `fixtures/signaling`.

O meio que leva as mensagens não importa: canal direto da rede local ou sinalizador na internet. Quem
está no meio pode atrasar ou descartar, e não consegue alterar, trocar o destino, reaproveitar nem
ampliar uma permissão.

## Sequência

```text
A (controla)                         B (recebe)
  convite   ─────────────────────────▶  a pessoa em B decide
  ◀─────────────────────────  autorização   (ou recusa)
  proposta  ─────────────────────────▶
  ◀──────────────────────────  resposta
```

Cada mensagem leva o SHA-256 da anterior. A assinatura da resposta cobre, portanto, a conversa inteira:
os desafios das duas pontas, o que foi pedido e concedido, a geração e as duas descrições de conexão,
com os resumos dos certificados do transporte e os candidatos de rede.

A descrição de conexão de A só é feita **depois** da autorização. Antes disso, B não conhece nenhum
endereço além do que o meio já revela.

## Mensagens

Mapas CBOR com chaves inteiras. `to` é sempre a chave pública do destino.

| Mensagem | Assina | Campos |
|---|---|---|
| convite | A | 1 versão, 2 sessão (16 bytes), 3 `to`, 4 desafio (32 bytes), 5 permissões pedidas, 6 caminho, 7 instante |
| autorização | B | 1 sessão, 2 `to`, 3 anterior, 4 desafio (32 bytes), 5 permissões concedidas |
| recusa | B | 1 sessão, 2 `to`, 3 anterior, 4 motivo |
| proposta | A | 1 sessão, 2 `to`, 3 anterior, 4 geração, 5 permissões, 6 descrição |
| resposta | B | 1 sessão, 2 `to`, 3 anterior, 4 geração, 5 permissões, 6 descrição |
| desistência | qualquer um | 1 sessão, 2 `to` |

- **Permissões**: bit 0 entrada, bit 1 imagem. Outro bit é erro. B concede no máximo o que foi pedido.
- **Caminho**: 1 somente rede local, 2 internet, 3 internet só por relay.
- **Motivo**: 1 a pessoa recusou, 2 ocupado, 3 incapaz de receber agora, 4 ninguém respondeu.

## Prazos e limites

| Item | Limite |
|---|---|
| Decisão da pessoa em B | 120 s |
| Da autorização à resposta | 30 s |
| Diferença tolerada entre relógios | 120 s, só para reconhecer convites antigos |
| Envelope | 16 KiB |
| Descrição de conexão | 12 KiB |

Os prazos contam no relógio monotônico de cada computador. O relógio de parede só serve para recusar um
convite antigo, com uma mensagem que pede para acertar as horas.

## O que é recusado

Assinatura de outra chave, destino diferente, sessão desconhecida ou já vista, mensagem fora da cadeia,
permissão desconhecida ou maior que a pedida, geração trocada, descrição vazia ou grande demais e
qualquer codificação fora do perfil. Toda recusa encerra a tentativa. Não há correção parcial.

Cada etapa consome a anterior no próprio código: depois de aceita uma resposta, não resta quem receba
outra.

## Renegociação

Na versão 1, mudar permissões, caminho ou descrição exige outra sessão, com outra decisão da pessoa em
B. Perder a conexão também. Não existe mensagem que altere uma sessão em andamento.
