# Roadmap

**A prova inicial na rede local foi concluída em 31 de dezembro de 2026.**
Linux e macOS trocaram os papéis no mesmo Wi-Fi, com e sem imagem sintética.
As 30 buscas encontraram o par certo em até três segundos. A conexão por
endereço funcionou nos dois sentidos, com oito sessões aceitas e duas recusas.
Na [série de 20 sessões](reports/lan-dupla.md), as 100.014 transições
de entrada sintética chegaram na ordem esperada.
Em uma [prova separada](reports/lan-dupla.md#movimento-do-ponteiro-no-mac),
o Linux enviou um movimento pelo Wi-Fi e a janela de ensaio no Mac recebeu
um evento. O agente foi iniciado pela bancada via SSH.

A [tela inicial](docs/suporte-lan.md#primeira-conexão) mostra um código e os
computadores salvos. O [ensaio pelo Wi-Fi](reports/lan-dupla.md#acesso-por-código-e-computador-salvo)
verificou o acesso autorizado sem prazo, a separação entre imagem e controle e a
revogação. O monitor físico do Mac ainda precisa de validação acompanhada.

Para repetir, use o [roteiro com entrada sintética](docs/operacao.md#duas-máquinas-na-mesma-rede-com-entrada-sintética).
Para o primeiro controle com periféricos físicos, siga o [guia local](docs/suporte-lan.md)
em máquinas dedicadas, com as telas à vista. Comece sem imagem.

## O que depende de outra etapa

A [lista de dependências técnicas](DEPENDENCIA-TECNICA.md) reúne os
critérios para fechar os itens abaixo. O primeiro ensaio é o de controle com dispositivos físicos.

| Próxima validação | Referência |
|---|---|
| Usar teclado e mouse físicos entre Linux e macOS sem internet e repetir nos demais sistemas | [N01 a N09](DEPENDENCIA-TECNICA.md#controle-no-mesmo-wi-fi) |
| Medir a apresentação em monitores reais, 1080p60 e custo de CPU a 1.000 Hz | [V06, Q01 e Q04](DEPENDENCIA-TECNICA.md#vídeo-e-desempenho) |
| Testar duas operadoras, relay contratado e reversão da implantação autorizada | [W06 e W07](DEPENDENCIA-TECNICA.md#internet-e-distribuição) |
| Conferir a candidata e demonstrar com pessoas nas duas pontas antes da aprovação | [R02 e R03](DEPENDENCIA-TECNICA.md#internet-e-distribuição) |

A [decisão de entrega](reports/decisao-final.md) mantém a versão em laboratório.
Publicação e implantação continuam pendentes.

## Como ler o progresso

Cada marca abaixo vale para o ambiente indicado. O [estado do projeto](docs/estado.md)
liga as afirmações aos testes e relatórios. A [matriz final](reports/matriz-final.csv)
separa as 50 combinações locais das 100 pela internet.

As matrizes de [rede local](reports/lan-matrix.csv) e [internet](reports/wan-matrix.csv)
separam **4 de 4 cenários no Wi-Fi com entrada sintética** e **46 de 47
cenários virtuais aprovados**. A VM não sustentou 1080p60. As 150 combinações
com periféricos físicos continuam pendentes.

Na raiz do projeto, `python3 -B ci/evidencias.py` mostra quantos cenários
passaram, falharam ou continuam em aberto. A mesma tabela aparece no resumo
do CI. O verificador confere a documentação e as matrizes. Para executar os
ensaios, siga o [roteiro da VM](docs/operacao.md).

## Integração dos ramos de origem

| Ramo retomado | Integração | Entrega |
|---|---|---|
| `feat/adaptador-linux` | [#6](https://github.com/frederico-kluser/kluser-kvm/pull/6) | Entrada em [X11](reports/x11.md) e [Wayland](reports/wayland.md), parada e diagnóstico |
| `feat/imagem-macos` | [#17](https://github.com/frederico-kluser/kluser-kvm/pull/17) | [Captura, compressão e decodificação no macOS](reports/video-mac.md) |
| `feat/internet` | [#20](https://github.com/frederico-kluser/kluser-kvm/pull/20) | [Rotas diretas e por relay](reports/wan-sim.md), incluindo renovação da reserva |
| `feat/adaptacao` | [#21](https://github.com/frederico-kluser/kluser-kvm/pull/21) | [Adaptação à rede](reports/congestionamento.md) e prioridade do controle |
| `feat/imagem-windows` | [#22](https://github.com/frederico-kluser/kluser-kvm/pull/22) | [Capturador isolado no Windows](reports/video-win.md) e correção do travamento em modo otimizado |
| `feat/imagem-linux` | [#24](https://github.com/frederico-kluser/kluser-kvm/pull/24) | [Captura por portal e PipeWire](reports/video-linux.md), H.264, VP8 e ligação dos três adaptadores ao aplicativo |

A integração prosseguiu com as [regressões do Windows](https://github.com/frederico-kluser/kluser-kvm/pull/25),
a [sessão online no aplicativo](https://github.com/frederico-kluser/kluser-kvm/pull/26),
os [ensaios de recuperação, privacidade e desempenho](https://github.com/frederico-kluser/kluser-kvm/pull/27),
os [ajustes de CPU e de controle no Wi-Fi](https://github.com/frederico-kluser/kluser-kvm/pull/28),
os [instaladores de teste](https://github.com/frederico-kluser/kluser-kvm/pull/29),
o [cadastro da chave pública](https://github.com/frederico-kluser/kluser-kvm/pull/30),
a [correção do fluxo de versão sem alterações](https://github.com/frederico-kluser/kluser-kvm/pull/31)
e o [ajuste dos prazos de devolução da captura](https://github.com/frederico-kluser/kluser-kvm/pull/32).

Os oito ramos de ensaio ficaram preservados no `origin`. As sondas e as
alterações intencionais para reproduzir defeitos exigem ambientes descartáveis.

| Ramo de ensaio | O que ficou no ramo | Como conferir a entrega |
|---|---|---|
| `test/ensaio-adaptacao` e `test/ensaio-adaptacao-b` | Duas seleções de testes de mídia, rede e controle | [Testes de adaptação](crates/media/tests/adaptacao.rs) e [congestionamento](reports/congestionamento.md) |
| `test/ensaio-linux` | Experiência que desliga a detecção de mudança de tamanho da tela | O [teste de X11](crates/platform-linux/tests/x11.rs) passou com o adaptador integrado e [detectou o defeito em uma cópia descartável](reports/x11.md#conferência-do-encerramento-ao-redimensionar) |
| `test/ensaio-imagem-macos` | Sonda do seletor em `crates/media-macos/tests/sonda` | [Resultados do seletor e dos codecs](reports/video-mac.md) |
| `test/ensaio-imagem-windows` e variantes `-b`, `-c` e `-d` | Captura e listas de defeitos introduzidos de propósito | [Resultados das 60 regressões](reports/video-win.md) |

## Controle local

- [x] **N01 a N07**. Exercitar os adaptadores com entrada sintética nos runners e
  verificar o encerramento sem depender da rede.
- [x] **N08 e N09 em laboratório**. Parear e controlar nos dois sentidos em
  [duas mesas X11](reports/m1-lan.md). Repetir [cem sessões](reports/lan-sim.md)
  com processos separados. Entregar o [guia local](docs/suporte-lan.md)
  e a [matriz LAN](reports/lan-matrix.csv).
- [x] **L01 em redes virtuais**. Encontrar o par nas [duas séries de 30 tentativas](reports/descoberta.md)
  em até três segundos. A meta é pelo menos 95%.
- [x] **N03, N04 e N07 no GNOME virtual**. Cancelar e autorizar os pedidos,
  ativar pela borda, sair com F8 e conferir a soltura na
  [janela de ensaio](reports/wayland.md#comprovado-no-gnome-sem-tela).
- [x] **F06**. Documentar as [permissões](docs/permissoes.md), incluindo a mudança
  do macOS 27.3 e as limitações do Wayland.
- [x] **Q01 no Windows**. Solicitar um relógio de 1 ms na sessão e encerrar o pedido
  ao sair, inclusive quando a imagem estiver desligada.
- [x] **S01**. Gravar, ler, trocar e apagar a identidade nos
  [cofres dos três sistemas](docs/estado.md#identidade-e-rotas), em runners descartáveis.
- [x] **L01 no Wi-Fi**. Encontrar o par e confirmar sua identidade em
  [30 de 30 buscas](reports/lan-dupla.md#descoberta-mdns), com pelo menos 95%
  em até três segundos.
- [x] **N08 e N09 com entrada sintética na LAN**. [Controlar nos dois sentidos](reports/lan-dupla.md)
  entre Linux e macOS pelo Wi-Fi e repetir com Linux em VM sem rota externa.
  Verificar o convite, a recusa, F8 durante arraste, a parada pelo destino
  e a perda simulada da interface.
- [ ] **N01 a N09 com periféricos físicos**. Seguir a [ordem de validação](DEPENDENCIA-TECNICA.md#controle-no-mesmo-wi-fi),
  começando por N08 sem internet.

## Retorno de tela

- [x] **V02 a V04**. Concluir os três adaptadores, ligá-los a `Config.studio`
  e executar o lint nativo em cada sistema.
- [x] Abrir em cada decodificador os [clipes H.264](fixtures/video) dos outros dois
  sistemas e conferir os números dos quadros.
- [x] **V07**. Reduzir a taxa, a cadência e a resolução quando a rede encolhe.
  Registrar os critérios de [vídeo](docs/video.md) e [transporte](docs/adr/rtc.md).
- [x] **Q04 em laboratório**. Consolidar as matrizes e concluir o
  [ensaio de duas horas](reports/benchmark-video.md) com verificações de entrada.
- [x] **V06 em laboratório**. Levar uma cena numerada da fonte no PipeWire
  até o visor do aplicativo em uma superfície virtual. Medir a entrada
  simultaneamente e separar o tempo de decodificação da leitura dos pixels.
- [x] **Imagem sintética pelo Wi-Fi**. Verificar o pedido separado, o aceite,
  a chegada da imagem e a saída por F8 [nos dois sentidos](reports/lan-dupla.md).
- [ ] **V06 e Q04 em hardware**. Medir da [captura até a apresentação](reports/m2-video-lan.md)
  em outro computador, sem internet. Comparar com a entrada sem imagem, validar
  1080p60 e preencher a matriz com resultados por monitor e sistema.

## Pela internet

- [x] **W05**. Integrar [cadastro manual, endereço do servidor, código e rota](docs/suporte-online.md)
  ao motor e às telas. Mostrar o caminho efetivo, renovar a autorização a cada
  15 s e parar em até 45 s sem renovação. Exercitar convite, recusa, cancelamento,
  perda do relay e perda do sinalizador.
- [x] **W06 em laboratório**. Verificar o inventário e ensaiar a retirada de
  uma rota com [serviço local](reports/piloto-online.md) e roteador simulado.
- [x] **W07 em laboratório**. Testar NAT, perda, corte e recuperação em redes
  isoladas. Registrar as rotas na [matriz WAN](reports/wan-matrix.csv).
- [ ] **W06**. Com autorização de implantação, ensaiar a volta atrás no ambiente
  de destino e implantar uma única rota seguindo o [roteiro](ops/deploy-signal.md).
- [ ] **W07**. Conferir a sessão direta e por relay contratado em duas operadoras
  independentes, nos dois sentidos e com e sem imagem.

## Qualidade e entrega

- [x] **Q01 em laboratório**. Medir a [entrada simulada](reports/benchmark-input.md),
  o retorno da captura, o custo do processo e o trânsito com vídeo.
- [x] **Controle em repouso**. Incluir no CI do Linux e do macOS a
  [verificação de movimento e F8 após três minutos sem entrada](tests/e2e/lan-sim/tests/sessoes/custo.rs).
- [x] **Q02 em laboratório**. Interromper interface, agente e tráfego cem vezes
  cada e repetir cem saídas por tecla. Medir separadamente a [devolução da
  captura e a soltura no destino](reports/recuperacao.md).
- [x] **Q03**. [Revisar a segurança e a privacidade](reports/revisao-seguranca.md)
  com internet e vídeo ativos, incluindo a revogação do par.
- [x] **R01**. Montar instaladores nativos, ícone e avisos de terceiros,
  incluindo os das fontes. Documentar [instalação e remoção](docs/instalar.md).
- [x] **R02 e R03 em laboratório**. Registrar a [compatibilidade](docs/compatibilidade.md),
  a [instalação](reports/instalacao-final.md), a [demonstração](docs/operacao.md)
  e a [decisão de entrega](reports/decisao-final.md).
- [x] **F02 e F05**. Documentar a [receita de compilação](docs/build.md) e
  [medir o tempo e o tamanho](reports/instalacao-final.md) dos programas e
  instaladores nos três sistemas.
- [x] **B8 no Wi-Fi**. Conferir [mais de cem mil transições](reports/lan-dupla.md#integridade-com-troca-de-papéis-no-wi-fi)
  de entrada sintética com troca de papéis e sem teclas ou botões presos.
- [ ] **Q01 em hardware**. Verificar os [perfis B1 a B8](docs/medicao.md)
  com dispositivos físicos, relógios calibrados e equipamentos desocupados.
- [ ] **R02 e R03**. Validar os artefatos da candidata e a demonstração final
  com pessoas nas duas pontas. Rever a decisão de entrega.
- [ ] Publicar a primeira versão depois da aprovação. O
  [PR de versão #2](https://github.com/frederico-kluser/kluser-kvm/pull/2)
  permanece separado desta integração.

## Observações para os próximos ensaios

- No macOS, comparar os dois codificadores em hardware. No runner, em 1080p60,
  a mediana foi 12,7 ms no comum e 18,7 ms no de baixa latência. O seletor do
  macOS 26.7.3 funcionou sem pedir a permissão geral de gravação da tela.
- No Windows, ao reabrir o seletor em cerca de um segundo ele pode vir vazio.
  A pessoa deve fazer outro pedido explícito. Conferir GPU, HDR, bateria e
  mudança de monitor no Windows 11.
- Entre dois NAT, a abertura direta pode demorar mais que a do relay. Medir o
  tempo por fase antes de atribuir a causa. O diagnóstico considera tanto perda
  da rota quanto falta de progresso. Não habilitar registros de bibliotecas que
  incluam endereços.
- Para repetir as provas sem periféricos, começar pelo [guia de operação](docs/operacao.md).
  Para acrescentar código, seguir o [contrato do projeto](AGENTS.md).
