# Segurança

O Kluser KVM lida com teclado, mouse e tela. Relatos de segurança têm prioridade sobre qualquer outra
coisa.

## Como relatar

Use o canal privado do GitHub:
**[Report a vulnerability](https://github.com/frederico-kluser/kluser-kvm/security/advisories/new)**.
Não abra issue, discussão ou pull request públicos.

Inclua, se puder: o que um atacante consegue, passos para reproduzir com dados fictícios, versão ou
commit, e sistema operacional. Não envie entrada, telas ou chaves reais.

Você recebe uma primeira resposta em até 72 horas. O projeto é mantido por voluntários, então o prazo
da correção depende da gravidade; combinamos com você a data de divulgação e damos crédito, se quiser.

## Versões atendidas

Só a versão mais recente recebe correções.

## O que conta como falha

- Controlar, ver a tela ou descobrir presença sem a autorização prevista.
- Impedir a tecla de saída, ou deixar o computador controlado com teclas presas de forma permanente.
- Fazer a parte `Somente LAN` trocar dados fora da rede escolhida.
- Expor em registro, arquivo ou rede: entrada, imagem, chaves, cookies, endereços ou negociação.

## Limites conhecidos

Um computador já comprometido está fora da proteção: quem controla o sistema operacional de uma ponta
controla o que ela envia ou aplica. A exclusividade de entrada reduz efeitos nos aplicativos comuns e
não isola contra outros programas com o mesmo acesso.
