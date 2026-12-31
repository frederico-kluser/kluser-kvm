# Escopo

Duas pessoas, ou a mesma pessoa em dois computadores. **A** controla, **B** recebe. Os papéis valem por
uma sessão e podem se inverter na próxima.

## Uso

| Cenário | O que acontece |
|---|---|
| Sem retorno de imagem | A pessoa vê a tela de B diretamente, porque os computadores estão lado a lado. A manda teclado e mouse. |
| Com retorno de imagem | A tela de B aparece em uma janela em A. O ponteiro usa posição absoluta quando B confirma a geometria do monitor. Sem essa confirmação, o movimento é relativo. |
| Somente imagem | A vê o monitor autorizado por B na rede local, sem abrir teclado ou mouse. |
| Rede local | O código localiza B. Um par salvo pode voltar por **Ver tela**. A busca por nome e a entrada por endereço ficam em **Mais opções**. |
| Pela internet | Um sinalizador entrega mensagens assinadas. A conexão é direta quando possível e por relay quando preciso. |
| Papéis invertidos | A sessão atual termina, e B convida A. São duas sessões, com duas decisões. |

O acesso direto vale só para um par que B autorizou, com a janela aberta, e pode ser
revogado. A pessoa em A decide quando abrir cada sessão. A versão 1 exclui áudio,
sincronização da área de transferência, arquivos, gravação, sessões simultâneas e
entrada antes do login.

## Exclusividade

“Exclusivo” quer dizer que o que se digita em A **não** chega aos programas de A.

| Situação | Exclusividade | Motivo |
|---|---|---|
| macOS, Windows, X11 | possível, em teclas comuns | o sistema entrega a entrada ao programa antes dos demais |
| Wayland com portal de captura | possível | o próprio compositor desvia a entrada |
| Wayland sem InputCapture | indisponível para controlar | o diagnóstico impede a captura e não tenta XWayland. Receber depende de RemoteDesktop |
| Combinações reservadas pelo sistema | indisponível | `Ctrl+Alt+Del`, bloqueio de tela e o botão de energia nunca chegam ao programa |

O diagnóstico mostra qual caso vale no computador em uso, antes de iniciar.

## Tecla de saída

F8 por padrão, configurável. O controle depende de ensaiar a tecla a cada sessão. Ver a tela dispensa o ensaio.
Ela encerra o controle em A sem depender da rede nem de B. No teclado de B, a tecla de saída dele também encerra.

## Exceções

| Exceção | Como é detectada | O que a pessoa vê | O que fica bloqueado |
|---|---|---|---|
| B recusa, ou ninguém responde em 120 s | recusa assinada, ou fim do prazo | motivo da recusa | a sessão toda |
| F8 indisponível (tecla de mídia, usada por outro programa) | o ensaio não vê a tecla | “Não recebemos a tecla. Escolha outra ou use Fn.” | controlar |
| Permissão negada ou revogada | consulta ao sistema antes e durante | qual permissão e onde concedê-la | só a função afetada |
| B sem tela utilizável, ou com a tela bloqueada | sem monitores, ou sessão bloqueada | “O outro computador está sem tela ativa.” | posição absoluta e imagem |
| Teclado ABNT2 em A e outro leiaute em B | teclas viajam pela posição física | aviso de que vale o leiaute de B | nada |
| Rede que isola os aparelhos | descoberta sem resposta e conexão direta recusada | “A rede não deixa os aparelhos se verem.” | rede local. Nada passa à internet sozinho |
| Perda de rede | 500 ms sem prova de vida | “A conexão caiu.” | o controle, nas duas pontas. Retomar exige nova sessão |
| Inversão de papéis com sessão ativa | convite recebido durante uma sessão | recusa por ocupado | a segunda sessão |
| Dois monitores ou escalas diferentes | geometria enviada por B | nada | nada. Sem geometria válida, só movimento relativo |

## Matriz

[`matriz.csv`](matriz.csv) lista as 150 combinações de origem, destino, rota e imagem. Toda célula
começa como `pendente`. Só muda com um relatório de hardware real, na coluna `evidencia`. Teste em
simulação ou em máquina virtual não aprova célula.

A bancada física prevista tem um Mac com Apple Silicon e um notebook com Windows 11 e Linux
em dual boot. Ela não cobre cenários que exigem duas instalações do mesmo sistema em uso
ao mesmo tempo, nem uma sessão entre os dois sistemas do notebook. A presença de um
equipamento na bancada não equivale à realização do teste.

A [matriz consolidada](../reports/matriz-final.csv) cruza cada célula com o relatório de rede
correspondente. As execuções em ambientes virtuais têm identificadores próprios nos relatórios
de [rede local](../reports/lan-matrix.csv) e [internet](../reports/wan-matrix.csv).
