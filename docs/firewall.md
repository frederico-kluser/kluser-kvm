# Firewall: portas e regras

O programa conecta de dois modos, e cada um pede algo diferente da rede:

- [Rede local](#rede-local): uma porta de entrada em quem recebe. Nada sai da rede.
- [Pela internet](#pela-internet): só saída. Nenhuma porta de entrada, e nada a mudar no roteador.

## Rede local

No modo somente rede local, o programa usa **uma** interface, escolhida pela pessoa, e só fala com
endereços dos prefixos diretamente ligados a ela. Se essa rede cair ou mudar, a sessão termina. Nada passa
para outra rede, VPN, relay ou internet.

A janela recebe pedidos por código na interface selecionada, sem multicast.
**Pausar** fecha a escuta inclusive ao reabrir. **Ativar código** reabre a porta.
O diagnóstico pela linha de comando não abre a recepção.

### Portas

| Para quê | Porta | Quem precisa receber | Quando |
|---|---|---|---|
| Encontrar computadores (mDNS) | 5353/UDP, multicast `224.0.0.251` e `ff02::fb` | os dois | enquanto procura ou se anuncia, até 120 s por vez |
| Negociar a sessão (TLS 1.3) | 19446/TCP | quem exibe o código ou recebe convites | enquanto a recepção estiver ativa |
| Teclado, mouse e imagem (DTLS e SRTP) | UDP, porta sorteada pelo sistema a cada sessão | nenhum, ver abaixo | durante a sessão |

Se a 19446 estiver ocupada, outra porta é usada e aparece na tela de quem recebe. A descoberta já informa a
porta certa. No endereço digitado à mão, escreva `endereço:porta`.

**A porta UDP não precisa de regra de entrada.** As duas pontas começam a enviar ao mesmo tempo, então um
firewall comum, que aceita a resposta de uma conversa iniciada aqui, deixa passar. Só é preciso liberar UDP
se o firewall também filtra a saída.

### O que o programa garante

- Cada soquete é preso ao endereço **e** à interface escolhida, não só à rota.
- Pacotes saem com TTL 1: um roteador no caminho os descarta, mesmo que alguém erre a configuração.
- Endereços recebidos do outro lado são conferidos contra os prefixos da interface antes de qualquer envio,
  e de novo no par de endereços escolhido, antes de a entrada ser admitida.
- Não há STUN, TURN nem consulta de DNS neste modo.

Implementação em `crates/net` e `crates/transport`, com os testes ao lado.

### Regras mínimas por sistema

Libere o **programa**, não a porta para todos, e só em rede privada.

#### Windows

Na primeira vez que você abrir a recepção, o Windows pergunta se o programa pode se comunicar. Marque apenas
**Redes privadas**. Se a rede de casa estiver como pública, mude em Configurações → Rede e Internet →
Propriedades da rede. Sem conta de administrador, quem administra o computador pode criar a regra:

```powershell
New-NetFirewallRule -DisplayName "Kluser KVM (rede privada)" -Direction Inbound -Action Allow `
  -Profile Private -Protocol TCP -LocalPort 19446 -RemoteAddress LocalSubnet `
  -Program "C:\caminho\kluser-kvm.exe"
```

#### macOS

São duas coisas separadas:

- **Rede local**: Ajustes do Sistema → Privacidade e Segurança → Rede Local. Sem ela o macOS responde que o
  destino é inalcançável, e o programa avisa que o bloqueio é daqui.
- **Firewall**, se estiver ligado: Ajustes do Sistema → Rede → Firewall → Opções, e permita conexões ao
  Kluser KVM.

#### Linux

Com `ufw`:

```bash
sudo ufw allow in proto tcp from 192.168.0.0/16 to any port 19446 comment 'Kluser KVM'
sudo ufw allow in proto udp from 192.168.0.0/16 to any port 5353 comment 'mDNS'
```

Com `firewalld`, na zona da rede de casa:

```bash
sudo firewall-cmd --zone=home --permanent --add-port=19446/tcp --add-service=mdns
sudo firewall-cmd --reload
```

Troque o prefixo pelo da sua rede.

### Quando não conecta

| O que a tela diz | O que costuma ser |
|---|---|
| Ninguém aparece na lista | multicast bloqueado no ponto de acesso. Digite o endereço mostrado em quem recebe |
| O sistema bloqueou o acesso à rede local | falta a permissão **deste** computador (macOS) ou uma regra de saída |
| O outro computador não respondeu | firewall de quem recebe, ou **isolamento de clientes** no Wi‑Fi, comum em rede de visitantes: os aparelhos veem a internet e não se veem |
| O outro computador não está em modo de recepção | a recepção fechou. Ela dura 120 s |
| Negociou, mas a conexão direta falhou | o TCP passou e o UDP não. Procure filtro de saída ou inspeção de tráfego nas duas pontas |

Nenhuma dessas falhas faz o programa tentar a internet.

## Pela internet

### Portas de saída

| Para quê | Destino | Porta | Se for barrada |
|---|---|---|---|
| Negociar a sessão (HTTPS) | o sinalizador que a pessoa configurou | 443/TCP | não há sessão pela internet |
| Descobrir o próprio endereço público (STUN) | o servidor que o sinalizador indicar | 3478/UDP | a conexão direta fica menos provável |
| Conexão direta (DTLS e SRTP) | o outro computador | UDP, porta sorteada em cada ponta | a sessão passa pelo relay |
| Relay (TURN) | o servidor que o sinalizador indicar | 3478/UDP, 3478/TCP ou 443/TCP com TLS | o programa tenta a seguinte |

As portas de STUN e relay são as usuais. As que valem são as dos endereços que o sinalizador entrega.

O relay é procurado por UDP. Se ele não responder em 0,4 s, também por TCP, e depois por TLS. Uma rede que só
deixa sair para a web precisa, portanto, da 443/TCP, e de um relay que a ofereça. Teclas e imagem ficam piores
por TCP e TLS: um pacote perdido segura os seguintes.

**Proxy HTTP não serve para o relay.** A saída tem de ser direta, mesmo que só por uma porta.

### O que o programa garante

- Nenhuma porta precisa ficar aberta. As duas pontas começam a enviar ao mesmo tempo, então um firewall comum
  toma o que chega como resposta e deixa passar.
- Só as placas físicas são usadas. Pacotes não vão por VPN, máquina virtual ou contêiner, mesmo com uma VPN
  ligada. Uma rede que só sai para a internet pela VPN não serve para este modo.
- No modo **só relay**, nenhum pacote vai direto ao outro computador, e ele não recebe os endereços deste. Um
  ensaio conta zero pacotes entre os dois.
- O certificado de um relay por TLS é conferido pelo sistema, com o nome do endereço. Se a rede intercepta o
  TLS, a conexão é recusada.
- Se a placa em uso cair ou trocar de endereço, a sessão termina em até 1 s. Outra depende de confirmação nova.

Fora do modo só relay, o outro computador fica sabendo os endereços deste, locais e público, porque é a eles que
ele se conecta.

### Quando não conecta

| O que a tela diz | O que costuma ser |
|---|---|
| O relay não respondeu | a saída é barrada em todas as portas dele |
| O endereço do relay não foi encontrado | DNS da rede, ou o computador está sem internet |
| O certificado do relay não é de confiança | a rede inspeciona conexões TLS, ou o relógio do computador está errado |
| O relay está sem lugar | muitas sessões ao mesmo tempo com a mesma conta |
| O relay recusou a credencial | a credencial venceu entre o pedido e o uso |
| Esta rede barra a conexão direta, e o servidor não oferece um relay | UDP barrado na saída. Outra rede resolve, ou um relay no sinalizador |
| A conexão direta não funcionou, e o servidor não oferece um relay | roteadores que trocam a porta a cada destino, comuns em empresas e redes móveis |
| O relay parou de responder | ele caiu, ou a rede entre este computador e ele |
| A rede deste computador mudou | cabo solto, outra rede Wi‑Fi ou endereço novo |

Essas falhas são provocadas de propósito em `crates/net/tests/pela_internet.rs` e em um laboratório no Linux,
descrito em [`reports/wan-sim.md`](../reports/wan-sim.md), sempre em um só computador.

**Não verificado**: redes de operadoras, empresas e hotéis, e um relay contratado. A placa que cai ou troca de
endereço só foi ensaiada no Linux. No Windows, conferir um certificado pode levar o sistema a consultar a
autoridade pela porta 80. Se ela for barrada, a conferência pode passar do prazo de 3 s, e isso também não foi
verificado.
