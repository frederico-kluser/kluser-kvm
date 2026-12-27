# Imagem da tela no Windows: evidências

O que o crate `kkvm-media-windows` faz para mostrar a tela e para abrir a que vem de outro computador, com o que
foi comprovado e o que não foi.

## Onde foi testado

| Ambiente | Versão | O que vale |
| --- | --- | --- |
| Runner `windows-2025` do GitHub | Windows Server 2025, compilação 26100, x64, 4 processadores lógicos, um monitor virtual de 1024 × 768 a 100% | Comportamento, cores e formato dos quadros, com o seletor, a captura, o codificador e o decodificador de verdade. Os tempos são de software: **a máquina não tem placa de vídeo**, e o processador faz também o papel dela (WARP). |
| Runners de Linux e macOS do GitHub | os do CI | Só a parte pura: cabeçalhos do H.264, tamanhos, escolha do monitor e provas dos codificadores. |

**Nada desta página foi visto em um Windows 11, com uma placa de vídeo, em HDR ou com mais de um monitor.** O Windows
Server 2025 tem o mesmo número de compilação do Windows 11 24H2, mas é outro produto. O que falta está em
[Falta comprovar](#falta-comprovar), com o passo a passo.

Os ensaios fazem parte do `cargo test` normal. Os que mostram janelas e capturam a tela só rodam nas máquinas
descartáveis do GitHub. Em qualquer outra, avisam que foram pulados. Quem responde ao seletor neles é a acessibilidade do
Windows, como um leitor de tela faria.

O ensaio de fechamento de uma janela travou em modo otimizado durante o desenvolvimento.
A [repetição isolada](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52171734485/job/161328363401)
localizou a espera entre a destruição da janela e o retorno da consulta de desaparecimento.
A captura agora atende o evento de fechamento do Windows sem perguntar pelo nome ou pelo tamanho
da janela destruída. Devolve o quadro pendente e cancela os avisos antes de fechar a sessão.
A thread que cria o item atende as mensagens do Windows até a captura terminar, inclusive
quando o item vem do seletor. Na [execução otimizada](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52174149558/job/161336126293),
o runner passou os três ensaios de fechamento e os dois de recuperação do decodificador
nas três repetições em `--release` (15 de 15). A captura detectou a janela fechada em
5,37 a 8,73 ms. No ensaio em que o criador do item fica em outra thread e só processa
mensagens entre quadros, o aviso de fim chegou em 505,67 a 506,26 ms. Esses tempos medem
a retirada da fonte de imagem. A tecla de saída tem uma medição própria.

As regressões específicas cobrem a devolução da textura, a retenção do lugar até o último leitor,
a recusa de um quadro-chave sem PPS, o tratamento de `MEError` e o prazo de um codificador sem resposta.
Quando um decodificador por software aceita a primeira chave sem devolver a imagem, o visor
tenta a mesma chave em um decodificador novo uma vez. Um quadro dependente sem imagem não
provoca a troca. O CI simula o primeiro resultado vazio e confere também o quadro seguinte.

## Ciclo de vida do seletor

No Windows Server do ensaio, [consultar a disponibilidade da captura](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52177289718/job/161346387732)
elevou a contagem de handles de 377 para 392 entre a quinta e a vigésima consulta. Guardamos
a disponibilidade da API por processo. Cada compartilhamento continua pedindo uma escolha explícita.
Mesmo com a consulta corrigida, [abrir o seletor no painel](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52178153183/job/161349318189)
deixou mais 35 handles entre a quinta e a quadragésima vez (377 para 412).

O executável `kluser-kvm-captura.exe`, ao lado do painel, atende uma escolha por processo.
Recebe a ordem pelo canal privado e espera o painel em primeiro plano. A captura só começa
depois da escolha e do primeiro pedido de quadro. O canal aceita um pedido por vez, valida
tamanho e formato e transporta o instante da captura. Perder o canal manda encerrar.
Se o auxiliar não estiver instalado, o painel continua podendo receber imagem e usar a entrada.

Na [prova com o auxiliar](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52179171208/job/161352411978),
as três execuções otimizadas repetiram 55 consultas e 40 aberturas cada. A contagem do
processo do painel ficou estável entre as medições. Cada coluna pertence a uma execução.

| Handles no painel | 1 | 2 | 3 |
| --- | ---: | ---: | ---: |
| 5ª e 55ª consultas | 316 → 316 | 310 → 310 | 310 → 310 |
| 5ª, 20ª e 40ª aberturas | 337 → 337 → 337 | 331 → 331 → 331 | 331 → 331 → 331 |

O pedido de foco entre o auxiliar e o painel é
[assíncrono no Windows](https://devblogs.microsoft.com/oldnewthing/20161118-00/?p=94745/).
A janela que abriga o seletor é um [popup do painel](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#owned-windows).
Ao sair do seletor, o auxiliar atende as mensagens da janela por até 500 ms e
confere se a janela de destino ainda pertence ao painel antes de devolver o teclado.

O painel pode ficar na frente por um instante e perder o foco para o próprio
seletor. O auxiliar espera que a moldura suma e o painel fique em primeiro
plano por 50 ms seguidos, dentro dos 500 ms. Só pede a volta do foco enquanto
o próprio popup está na frente. O teste com três janelas verifica que o
auxiliar respeita a troca de aplicativo.

Na [repetição em modo otimizado](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52185188649/job/161371988693)
passaram três séries de 12 testes e mais 15 cancelamentos seguidos. Ao perder
o canal com o painel, o seletor fechou entre 73,08 e 75,93 ms depois.
A contagem de handles permaneceu estável entre a quinta e a quadragésima abertura.

## Regressões nos ensaios de vídeo

Os registros dos ensaios
[B](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52088494793/job/161061428391),
[C](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52088520317/job/161061506382)
e [D](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52088546190/job/161061588060)
somavam 33 defeitos detectados, quatro despercebidos e 23 sem conclusão.
[Os 27 pendentes](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52185188649/job/161371988442)
foram detectados no mesmo runner. Incluem ignorar o aviso de erro do codificador,
aceitar uma chave sem PPS, reter a textura de captura e devolver o lugar de
uma imagem ainda em uso.

Para comparar toda a lista na mesma revisão, a bancada aplicou uma alteração
por vez em uma cópia descartável. Adaptou os trechos que mudaram desde os
ramos originais. Por exemplo, a verificação da janela fechada agora passa
pela fila de mensagens. O primeiro ensaio conjunto confirmou 58 falhas. Um
teste observava a retirada da fonte sem conferir o encerramento da sessão.
Outro não produziu um resultado conclusivo. A repetição verificou o fim da
borda enquanto a thread que mostra a imagem estava ocupada e o fechamento
único da fila, separadamente.

Na [série completa](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52187340249/job/161378849008)
os testes falharam nos 60 casos esperados. A versão íntegra passou antes e
depois. Erro de compilação, ausência de teste ou estouro de prazo não contam
como detecção. O [programa de ensaio](https://github.com/frederico-kluser/kluser-kvm/blob/4147d9557858f77d247db620f1751c74ac950dbc/ci/defeitos.py)
e a [lista das alterações e dos filtros de teste](https://github.com/frederico-kluser/kluser-kvm/blob/4147d9557858f77d247db620f1751c74ac950dbc/ci/defeitos.json)
ficam no histórico do PR. A suíte contínua conserva os testes de regressão.

## Critérios

### Mostrar

| Critério | Situação | Evidência |
| --- | --- | --- |
| Nada é capturado antes da escolha, nem depois dela sem quem veja | comprovado no runner | `antes_da_vez_nada_e_capturado`: a borda do sistema nem aparece |
| Escolher um monitor mostra aquele, e diz onde ele fica | comprovado no runner | `escolher_o_monitor` |
| Uma janela no lugar de um monitor não tem lugar: o ponteiro fica relativo | comprovado no runner | `escolher_uma_janela` |
| Desistir é `Cancelled`, e o teclado volta para a janela de antes | comprovado no runner | `desistir` |
| Encerrar fecha o seletor de verdade, em qualquer momento da abertura, e ele não aparece depois | comprovado no runner | `encerrar_fecha_o_seletor`, de 0 a 400 ms depois do pedido |
| Encerrar fecha a captura na hora, mesmo com a thread dela presa, e a borda do sistema some | comprovado no runner | `encerrar_nao_espera_a_thread_ocupada`, `a_captura_que_abre_tarde_nao_fica` |
| Fechar a janela mostrada encerra com `SourceGone`; minimizar ou esconder, não | comprovado no runner | `a_janela_que_some_encerra`, `a_janela_que_some_e_notada` |
| Retirar o monitor encerra com `SourceGone` | comprovado só com a lista de monitores simulada | `o_monitor_muda_de_lugar` |
| Um monitor que muda de lugar diz o lugar novo antes, e nenhuma imagem do antigo sai depois | comprovado com o lugar simulado | `o_monitor_muda_de_lugar`: a tela muda bem na hora da troca |
| Perder a placa encerra com `Failed`, e nenhuma imagem errada sai antes disso | comprovado com uma placa em software arrancada de propósito | `a_placa_que_cai_encerra` |
| O ponteiro vem desenhado na imagem | comprovado no runner | `o_monitor_tem_ponteiro_e_borda` |
| A borda do sistema aparece com a captura e some com ela | comprovado no runner | `o_monitor_tem_ponteiro_e_borda` |
| O que se protege de capturas sai preto | comprovado no runner | `conteudo_protegido_nao_aparece` |
| Uma rede parada por 2 s não acumula: saem os dois quadros que já tinham a vez, e o seguinte é de agora | comprovado no runner | `a_rede_parada_nao_acumula` |
| Uma tela parada se repete a cada 250 ms, e um pedido de quadro-chave não espera uma mudança | comprovado no runner | `a_tela_parada_se_repete` |
| Uma janela esticada sem parar continua à vista | comprovado no runner | `a_janela_esticada_continua_a_vista` |
| Abrir e fechar 50 vezes a captura, e 40 vezes o seletor, mantém o uso de recursos nos limites do ensaio | comprovado no runner | `abrir_e_fechar_nao_deixa_nada`, `abrir_e_fechar_o_seletor_nao_deixa_nada` |
| Mais de um monitor, rotação, escalas diferentes, HDR de verdade e troca de placa | não verificado | Precisa de um Windows 11. |

### Comprimir e abrir

| Critério | Situação | Evidência |
| --- | --- | --- |
| Cada imagem vira um quadro na hora, e cada quadro vira a imagem dele antes de o seguinte entrar | comprovado no runner | `um_entra_um_sai`; `cada_quadro_das_amostras_abre_assim_que_entra`, com todos os arquivos de `fixtures/video` |
| H.264 High até o nível 4.2, Annex B, sem reordenação, com SPS e PPS antes de cada quadro-chave e as cores ditas no VUI | comprovado no runner | `um_entra_um_sai`, `todo_quadro_chave_traz_o_cabecalho` |
| Quadro-chave só quando pedido, ou com outro tamanho | comprovado no runner | `nenhum_quadro_chave_sem_pedido`, em 3600 quadros; `a_qualidade_muda_no_meio` |
| Outra taxa de bits não recomeça o vídeo | comprovado no runner | `a_taxa_muda_sem_quadro_chave` |
| De janelas minúsculas a telas largas ou em pé, todo tamanho abre | comprovado no runner | `todo_tamanho_abre`, em 12 tamanhos de 64 × 64 a 4096 × 506 |
| Um quadro cortado, estragado ou de outra coisa não vira imagem, e o próximo quadro-chave recomeça | comprovado no runner | `o_que_nao_abre_nao_mostra_nada` |
| As cores são as da BT.709, de 16 a 235 | comprovado no runner | `cada_valor_e_o_da_bt709`: erro de no máximo 0,5 em 255 em relação à conta exata |
| A imagem de uma tela em HDR sai como a de uma comum, com o branco certo | comprovado com a luz linear em uma tela comum | `hdr_vira_a_mesma_imagem`, `a_luz_linear_da_a_mesma_cena`, `a_tela_sai_do_hdr` |
| Um codificador de placa que segura imagens, troca as cores, ignora ou inventa quadros-chave, trava ou para é recusado | comprovado com um codificador simulado | `a_prova_recusa_cada_defeito` |
| Um codificador de placa que para no meio dá lugar ao do processador, sem perder nenhuma imagem | comprovado com um codificador simulado | `a_placa_que_para_da_lugar_ao_processador` |
| Um decodificador de placa que abre diferente, ou que morre, dá lugar ao do processador | comprovado com o do processador nos dois papéis | `a_placa_precisa_concordar_com_o_processador`, `um_decodificador_que_morre_da_lugar_a_outro` |
| Comprimir e abrir na placa | não verificado | O runner não tem uma. |

## Quem comprimiu e quem abriu

No runner só existem os da Microsoft, no processador: `CMSH264EncoderMFT` e `CMSH264DecoderMFT`. Nenhum codificador de placa
foi encontrado, e a “placa” em software não abre vídeo. Tudo saiu em High, nível 4.2.

`fixtures/video/windows.h264` é desse codificador: 12 quadros de 640 × 360 a 30 por segundo e 4 Mbit/s, números de 1 a 12,
com quadros-chave só no 1 e no 7. Cada quadro tem três fatias. Para refazê-lo, `gravar_a_amostra` escreve o arquivo no
registro:

```text
cargo test --release -p kkvm-media-windows -- --ignored --nocapture gravar_a_amostra
```

**Um quadro entra, uma imagem sai.** O decodificador da Microsoft só faz isso no modo de baixa latência. Sem ele a primeira
imagem sai depois de quase vinte quadros. O pedido precisa ser um número (`VT_UI4`): com um booleano, ele é recusado. O
codificador dela, no mesmo modo, também devolve cada quadro na hora. Se uma imagem atrasada aparecer mesmo assim, ela
é descartada, e nunca passa pela de outro quadro: cada uma volta com o número do quadro que a gerou.

**Os da placa passam por uma prova**, porque cada fabricante escreve o seu:

- O codificador comprime três quadros de ensaio antes de valer, e o decodificador do processador abre e confere cada um.
  Se nenhum passa, vale o da Microsoft. Se um para no meio, o da Microsoft continua, com um quadro-chave.
- O decodificador abre as quatro primeiras imagens junto com o do processador, e elas têm de ser iguais byte a byte. O H.264
  não deixa margem para diferença. Quem aparece na tela enquanto isso é a do processador.

## Tempos

Medições do passo `medir_o_compartilhamento` do [ensaio de Windows](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52087435344)
com janela sintética e captura direta no processo de teste. Não incluem o canal do auxiliar. Os três números de cada coluna são mediana, p95 e p99 em milissegundos.
Este passo produziu as medidas abaixo. A execução experimental completa teve falhas em outros passos.

| Pedido | Primeiro quadro | Quadros/s | Captura até o quadro comprimido | Abrir o quadro | CPU em núcleos |
|---|---:|---:|---:|---:|---:|
| 1080p60 | 113 ms | 43,5 | 35,24 / 46,97 / 52,46 | 7,20 / 13,16 / 13,59 | 2,61 |
| 720p30 | 99 ms | 30,1 | 42,14 / 68,99 / 78,20 | 1,74 / 2,84 / 3,34 | 2,33 |
| 360p60 | 72 ms | 59,5 | 11,21 / 17,72 / 18,16 | 0,58 / 0,70 / 0,82 | 0,51 |

O caminho por software ficou abaixo de 60 quadros/s em 1080p. A medição inclui a janela de
ensaio e o decodificador na mesma máquina. Faltam a travessia da rede e a apresentação no outro monitor.

## Cópias por quadro

| Caminho | Cópias dos pixels | Pela memória do processador |
| --- | --- | --- |
| Da captura ao codificador da placa | nenhuma: a placa desenha direto da textura da captura na textura que o codificador lê | nada |
| Da captura ao codificador do processador | uma, da placa para uma textura que o processador lê, e outra para o codificador | uma imagem em NV12 |
| Do decodificador do processador à janela | nenhuma: os planos são emprestados enquanto a imagem vive | a própria imagem |
| Do decodificador da placa à janela | uma, da placa para uma textura que o processador lê, e que é emprestada | uma imagem em NV12 |

O quadro já comprimido, de poucos KB, é copiado duas vezes de cada lado. O sistema faz uma cópia dele, da tela para a
textura da captura.

## Captura e seletor

O Windows não documenta quase nada disto. Foi medido no runner:

- **O seletor só abre se a janela-dona está na frente e à vista.** Se não está, ele termina em poucos milissegundos, como se a
  pessoa o tivesse fechado. A dona aqui é uma janela sem tamanho, no meio da janela do programa. Se outro programa está na
  frente, o seletor espera a pessoa voltar a este.
- **Cancelar a operação ou destruir a dona não o fecha.** Só a moldura dele, que é uma janela do Explorer, atende a um
  pedido de fechar. Ela é reconhecida pelo título, que leva o da dona e aparece no alto do seletor.
- **O seletor não diz qual monitor foi escolhido.** O que volta tem um nome e um tamanho. O lugar só é dito se um único
  monitor teria aquele nome e aquele tamanho, e se nenhuma janela tem aquele título. Dois monitores iguais ficam sem lugar.
- **O aviso de que uma janela fechou depende da fila de mensagens da captura**
  ([o WebRTC tem a mesma dificuldade](https://webrtc.googlesource.com/src/+/main/modules/desktop_capture/win/wgc_capturer_win_unittest.cc)).
  A thread da captura mantém a inscrição em `Closed` e atende sua fila sem esperar por mensagens.
  A consulta acontece com imagem nova e com a tela parada. Esconder ou minimizar a janela preserva a captura.
- **Uma captura aberta não muda de tamanho.** O sistema tem uma chamada para isso
  ([`Recreate`](https://learn.microsoft.com/en-us/uwp/api/windows.graphics.capture.direct3d11captureframepool.recreate)),
  mas com a tela parada nenhuma imagem veio depois dela. Uma captura nova do mesmo item dá a primeira em 22 a 55 ms. Por
  isso a nova abre antes de a antiga fechar, e a borda não pisca.
- **Uma placa perdida não faz nada falhar.** As chamadas continuam dando certo, e a última imagem seria repetida para sempre.
  Só perguntando a ela (`GetDeviceRemovedReason`) se sabe, e isso é feito a cada quadro.

## Conversão de cor própria

O plano era o processador de vídeo da placa (`ID3D11VideoProcessor`). Ele não existe em máquinas virtuais nem no desenho por
software, e a cor que dá depende do fabricante. No lugar dele há um desenho comum, com dois programas curtos na placa: um para a
luz e outro para a cor. Ele dá o mesmo resultado em toda máquina, ajusta o tamanho usando todos os pixels, põe a cor onde o H.264
manda e trata o HDR na mesma passada. A imagem não sai da placa. Uma placa antiga, que não desenha em NV12, é trocada pelo
processador.

Em HDR, o branco comum é o que a pessoa ajustou no Windows, e o que passa dele vira branco. Se a pessoa liga ou desliga o HDR, ou
muda o branco, a captura se acerta em até um segundo.

## O que quem usa este crate precisa saber

1. **`share()` precisa de uma janela do programa na frente.** Sem ela, por exemplo a partir do ícone da bandeja, o seletor
   espera até a pessoa abrir a janela, sem dizer nada. A interface deveria trazer a janela para a frente antes.
2. **`encodes()` e `decodes()` carregam a biblioteca de vídeo.** Na medição acima, a primeira consulta para abrir
   demorou 8,66 ms e a de mostrar, 32,42 ms. Faça a consulta fora da thread da janela.
3. **Descartar o `Closer` encerra a entrega de quadros** e fecha o canal do auxiliar. A supervisão
   dá 2 s para a saída e força a parada se necessário. O painel espera no máximo 2,5 s pela supervisão.
   Essa espera ocorre fora do caminho da tecla de saída.
4. Um pedido de quadro-chave com a tela parada pode esperar até 250 ms, porque quem captura só olha o pedido quando tem a vez.
5. Uma janela minimizada continua com a última imagem.
6. O programa fica com o COM ligado depois da primeira consulta, em modo de várias threads. As threads que o iniciam de
   outro modo, como a da interface, não mudam.
7. Enquanto a tela é mostrada, o relógio do processo é mais preciso e ele não é desacelerado quando a janela está
   minimizada. Isso gasta um pouco mais de bateria, e acaba com a captura.
8. As edições N do Windows só têm imagem com o Media Feature Pack. Sem ele o programa abre, e as listas vêm vazias.
9. Uma janela que se protege de capturas aparece preta. O programa não contorna isso.

## Outras decisões

- **Um auxiliar por escolha** mantém o seletor e a captura na mesma thread. A recepção usa uma thread do painel.
- **O ritmo não depende do relógio comum do Windows**, em que uma espera acaba de 16 em 16 ms, o tempo de um quadro inteiro.
  O pedido de 1 ms começa com `timeBeginPeriod(1)` e termina com `timeEndPeriod(1)` se foi aceito.
  A captura e a aplicação da entrada fazem o próprio pedido durante a sessão, inclusive sem vídeo. O Windows 11
  [ignora esse pedido](https://learn.microsoft.com/en-us/windows/win32/api/timeapi/nf-timeapi-timebeginperiod) quando a janela do
  programa está minimizada ou coberta, e na bateria
  [desacelera o programa](https://learn.microsoft.com/en-us/windows/win32/procthread/quality-of-service). As duas economias ficam
  proibidas enquanto a tela é mostrada. Essa parte segue a documentação e não foi medida.
- **O SPS é reescrito.** O codificador da Microsoft não diz as cores. O cabeçalho enviado diz BT.709, a faixa de 16 a 235 e
  `max_num_reorder_frames = 0`.
- **Quadros maiores que o combinado são recusados** antes de chegar ao decodificador, que reservaria memória para eles.
- **Tamanhos**: lados pares, de 64 a 4096. Codificadores de placa só a partir de 160.
- **`Denied`** é o acesso negado que o sistema devolver. Um programa comum não precisa de permissão para usar o seletor.
- **O contrato em `crates/media` não mudou.**

## Falta comprovar

- Em Windows 11 com GPU, usar uma janela de ensaio com contador de quadros. Comparar a cor
  e a ordem ao abrir pelo processador e pela placa, medir 720p30 e 1080p60 e registrar descartes.
- Escolher entre dois monitores iguais, girar e remover um monitor. Conferir o ponteiro relativo
  quando a posição for ambígua e o fim do compartilhamento quando a fonte sumir.
- Com HDR, trocar o nível de branco durante a captura. Em bateria, cobrir e minimizar a janela.
  Medir cadência, uso de CPU e consumo em cada caso.
- Repetir em uma edição N com e sem o Media Feature Pack e confirmar que a entrada funciona em ambas.

## Sugestões

Se o seletor voltar vazio logo depois de uma escolha, trazer a janela para a frente e fazer
um novo pedido explícito. Esse comportamento intermitente foi observado ao reabrir em cerca
de um segundo. Uma escolha cancelada nunca autoriza uma nova captura.
