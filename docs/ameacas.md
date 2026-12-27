# Ameaças e defesas

## Quem vê o quê

| Parte | Vê | Não vê |
|---|---|---|
| Processo de captura e injeção (`kluser-kvm-agent`) | teclas e ponteiro durante a sessão ativa | rede, chaves de identidade, lista de pares |
| Aplicativo (`kluser-kvm`) | tudo o que passa na sessão, em memória. Repassa os pacotes de entrada sem abri-los | nada fora dela |
| Cofre do sistema | a semente da identidade | sessões e pares |
| Rede local | que há um Kluser KVM visível durante 120 s, endereços, volume e ritmo do tráfego | apelido, identidade, teclas, imagem |
| Sinalizador, no modo online | quais identidades se falam, quando e de que endereço | mensagens de controle, imagem, chaves privadas. Não consegue alterar o que entrega |
| Servidor STUN, no modo online | o endereço público deste computador, ao abrir a sessão | com quem ele vai falar |
| Relay, no modo online | endereços, volume e ritmo | conteúdo, que segue cifrado entre as pontas |
| Par autorizado | o que a pessoa em B permitiu, enquanto durar | qualquer coisa depois do fim da sessão |

Enquanto a recepção está aberta, quem está na mesma rede e **pergunta** consegue saber a chave pública de B,
porque é com ela que B prova quem é. Quem só escuta não a vê. A chave não dá acesso a nada, mas permite
reconhecer o mesmo computador em outra ocasião. Fora desses 120 s não há porta aberta.

O ritmo dos pacotes revela **quando** alguém digita, inclusive em redes cifradas. Não revela a tecla. É
uma limitação conhecida.

## Riscos

Prazos: `limpeza` é até quando as teclas mantidas em B estão soltas.

| Risco | Quem decide | Defesa | Estado final e prazo | Teste negativo |
|---|---|---|---|---|
| Homônimo na rede local | a pessoa, comparando 60 dígitos nas duas telas | confiança só na chave. Nome repetido gera aviso e não substitui ninguém | sem sessão | `crates/pairing/tests`: nome repetido, terceiro, outra ficha |
| Alguém no meio durante o pareamento | as duas pessoas | número de segurança cobre as duas chaves inteiras. Exige as duas confirmações em 120 s | não pareado | `crates/pairing/tests`: recusa, prazo, uma ponta só |
| Mensagem antiga ou de outra sessão | programa | cadeia de resumos, sessão única, prazo monotônico | tentativa encerrada | `crates/signaling-protocol/tests`: repetição, troca entre sessões |
| Sinalizador malicioso ou inconsistente | programa | mensagens assinadas de ponta a ponta. Certificados do transporte dentro da assinatura | tentativa encerrada | troca de cada byte da proposta. `crates/online/tests`: mensagem de estranho, validade maior que o contrato |
| Terceiro com o cookie da borda | sinalizador | o acesso exige a chave de uma instalação registrada | nada é liberado | `crates/online/tests`: cookie sem prova da instalação |
| Entrada na borda vence durante o uso | programa | a página de entrada nunca vale como resposta. Nenhum código é aceito com o modo online ativo | a validade vence em até 45 s, limpeza ≤ 750 ms | `crates/online/tests`: borda vencida durante o uso |
| Sinalizador fora do ar | programa | sessão em curso segue até o fim da autorização, de até 45 s | encerra ao vencer, limpeza ≤ 750 ms | `crates/session/tests`: autorização vencida |
| Identidade trocada no par | a pessoa, ao parear de novo | a chave nova é desconhecida. A antiga continua sem valer para a nova | sem sessão | `crates/identity/tests`: rotação |
| Permissão parcial | pessoa em B | concessão separada de entrada e imagem. A nunca recebe mais que o pedido | só o permitido | `crates/signaling-protocol/tests`: concessão maior |
| A aprova a si mesmo pela tela de B | programa | enquanto há entrada remota, aprovações e ajustes em B só aceitam entrada física | aprovação ignorada | `crates/engine/tests`: pedidos feitos durante e logo depois do controle |
| Computador compartilhado | sistema | identidade e pares no escopo do usuário. Bloquear ou trocar de usuário encerra | encerra, limpeza ≤ 750 ms | `crates/session/tests`: troca de área de trabalho |
| Perda da tecla de saída | programa | ensaio obrigatório. Filtro perdido ou lento encerra na hora | encerra em A sem rede | `crates/guard/tests`: filtro perdido, supervisão |
| Tecla presa em B | programa em B | quem recebe guarda o que pressionou e solta tudo em 500 ms sem prova de vida | limpeza ≤ 750 ms | `crates/receiver/tests`: silêncio, falha ao injetar. `crates/agent`: corte em cada sentido |
| Pessoa em B quer o computador de volta | pessoa em B | a tecla de parada física, o botão da interface ou disputar uma tecla que A segura encerra | encerra, limpeza ≤ 750 ms | `crates/receiver/tests`: entrada local |
| Inundação de mensagens | programa | tamanhos fixos, filas limitadas, tentativas por origem. Fila cheia encerra em vez de atrasar | encerra | `crates/guard/tests`: fila cheia |
| Aplicativo travado | processo de captura | sem prova de vida da interface e da rede em 500 ms, devolve o teclado | encerra em A | `crates/guard/tests`: supervisão. `crates/agent/tests`: painel sem pulso. `crates/engine/tests`: interface travada |
| Processo de captura morto | sistema e aplicativo | o sistema devolve o teclado quando o processo termina. O aplicativo inicia outro só para soltar teclas em B | encerra | `crates/agent/tests`: um processo novo solta o que ficou |
| Sistema travado ou sem energia em A | ninguém em A | B percebe o silêncio | limpeza em B ≤ 750 ms | corte de rede no ensaio de ponta a ponta |
| Sistema travado em B | ninguém em B | nada a fazer de A. As teclas ficam com o sistema de B | A sai em 500 ms | não há teste automático |

## Fora da proteção

- **Um computador já comprometido.** Quem controla A ou B vê e altera o que passa nele. A cifra protege o
  caminho, não as pontas.
- **Outros programas com o mesmo privilégio.** No X11, qualquer programa lê o teclado. No Windows e no
  macOS, outro filtro pode ver a entrada antes deste.
- **Áreas protegidas.** Tela de login, UAC, senha do macOS e telas bloqueadas não recebem nem entregam
  entrada. O programa não tenta contornar isso.
- **Tráfego.** Endereços, volume e ritmo ficam visíveis para a rede.
