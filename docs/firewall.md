# Rede local: portas e regras

No modo somente rede local, o programa usa **uma** interface, escolhida pela pessoa, e só fala com
endereços dos prefixos diretamente ligados a ela. Se essa rede cair ou mudar, a sessão termina. Nada passa
para outra rede, VPN, relay ou internet.

## Portas

| Para quê | Porta | Quem precisa receber | Quando |
|---|---|---|---|
| Encontrar computadores (mDNS) | 5353/UDP, multicast `224.0.0.251` e `ff02::fb` | os dois | enquanto procura ou se anuncia, até 120 s por vez |
| Negociar a sessão (TLS 1.3) | 19446/TCP | quem recebe o controle | só com a recepção aberta |
| Teclado, mouse e imagem (DTLS e SRTP) | UDP, porta sorteada pelo sistema a cada sessão | nenhum, ver abaixo | durante a sessão |

Se a 19446 estiver ocupada, outra porta é usada e aparece na tela de quem recebe. A descoberta já informa a
porta certa. No endereço digitado à mão, escreva `endereço:porta`.

**A porta UDP não precisa de regra de entrada.** As duas pontas começam a enviar ao mesmo tempo, então um
firewall comum, que aceita a resposta de uma conversa iniciada aqui, deixa passar. Só é preciso liberar UDP
se o firewall também filtra a saída.

## O que o programa garante

- Cada soquete é preso ao endereço **e** à interface escolhida, não só à rota.
- Pacotes saem com TTL 1: um roteador no caminho os descarta, mesmo que alguém erre a configuração.
- Endereços recebidos do outro lado são conferidos contra os prefixos da interface antes de qualquer envio,
  e de novo no par de endereços escolhido, antes de a entrada ser admitida.
- Não há STUN, TURN nem consulta de DNS neste modo.

Implementação em `crates/net` e `crates/transport`, com os testes ao lado.

## Regras mínimas por sistema

Libere o **programa**, não a porta para todos, e só em rede privada.

### Windows

Na primeira vez que você abrir a recepção, o Windows pergunta se o programa pode se comunicar. Marque apenas
**Redes privadas**. Se a rede de casa estiver como pública, mude em Configurações → Rede e Internet →
Propriedades da rede. Sem conta de administrador, quem administra o computador pode criar a regra:

```powershell
New-NetFirewallRule -DisplayName "Kluser KVM (rede privada)" -Direction Inbound -Action Allow `
  -Profile Private -Protocol TCP -LocalPort 19446 -RemoteAddress LocalSubnet `
  -Program "C:\caminho\kluser-kvm.exe"
```

### macOS

São duas coisas separadas:

- **Rede local**: Ajustes do Sistema → Privacidade e Segurança → Rede Local. Sem ela o macOS responde que o
  destino é inalcançável, e o programa avisa que o bloqueio é daqui.
- **Firewall**, se estiver ligado: Ajustes do Sistema → Rede → Firewall → Opções, e permita conexões ao
  Kluser KVM.

### Linux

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

## Quando não conecta

| O que a tela diz | O que costuma ser |
|---|---|
| Ninguém aparece na lista | multicast bloqueado no ponto de acesso. Digite o endereço mostrado em quem recebe |
| O sistema bloqueou o acesso à rede local | falta a permissão **deste** computador (macOS) ou uma regra de saída |
| O outro computador não respondeu | firewall de quem recebe, ou **isolamento de clientes** no Wi‑Fi, comum em rede de visitantes: os aparelhos veem a internet e não se veem |
| O outro computador não está em modo de recepção | a recepção fechou. Ela dura 120 s |
| Negociou, mas a conexão direta falhou | o TCP passou e o UDP não. Procure filtro de saída ou inspeção de tráfego nas duas pontas |

Nenhuma dessas falhas faz o programa tentar a internet.
