# Estado e evidências

O Kluser KVM está em teste. Uma afirmação aparece aqui como verificada quando há
uma prova que falharia se ela fosse falsa. Cada linha delimita o ambiente da prova.
**Nenhuma das 150 combinações de hardware foi aprovada.** Para escolher um
cenário de laboratório, consulte a [compatibilidade](compatibilidade.md) e o
[roteiro de operação](operacao.md).

## Entrada e sessão

| Parte | Onde foi exercitada | Evidência |
|---|---|---|
| Protocolo binário, transições e máquina de estados | Simulações com duplicação, perda, atraso e reordenação | [Pacotes](../crates/wire/tests), [sessão](../crates/session/tests), [cliques e arrastes](../crates/input-flow/tests) |
| Tecla de saída local, supervisão e limpeza de quem recebe | Simulações com falha unilateral, aplicação parcial e encerramento concorrente | [Guarda](../crates/guard/tests), [recepção](../crates/receiver/tests), [processos](../crates/agent/tests/processo.rs) |
| Posições de teclas | Comparação com tabelas dos sistemas | [Mapa](../crates/input-map/tests) e [leiautes](teclas.md) |
| Lançamento do agente e diagnóstico pelo aplicativo | Programas nativos nos runners | [Testes do agente instalado](../apps/agent/tests) e [CI](../.github/workflows/ci.yml) |
| Entrada do macOS | Runner macOS 26.7.3, dispositivos simulados | [Captura e aplicação](../reports/macos-entrada.md) |
| Ponteiro no macOS 27.2 | Origem Linux sintética e agente instalado em sessão SSH. Um evento entregue à janela real no Mac pelo Wi-Fi | [Ensaio separado](../reports/lan-dupla.md#movimento-do-ponteiro-no-mac) |
| Pedidos e estados das permissões no Mac | Marcador em disco, atualização de estados simulados e indicadores na janela da bancada. A abertura pelo Finder com dados em volume externo e assinatura estável segue pendente | [Permissões](permissoes.md#macos), [janela](../reports/lan-dupla.md#movimento-do-ponteiro-no-mac) e [teste de interface](../crates/ui/tests/telas/desenho.rs) |
| Entrada do Windows | Windows Server 2025, teclado e mouse simulados | [Captura e aplicação](../reports/windows-entrada.md) |
| Entrada do Linux | Xvfb, KDE Plasma e GNOME 50.1 sem tela e dublês de portais | [X11](../reports/x11.md) e [Wayland](../reports/wayland.md) |
| Continuidade da sessão após três minutos de repouso | macOS 27.2 arm64, quatro processos em loopback, 1.000 movimentos sintéticos seguidos da saída por F8 | [Ensaio de repouso](../tests/e2e/lan-sim/tests/sessoes/custo.rs) |
| Interrupção da interface, agente, tráfego e saída por tecla | 100 sessões por caso em VM, com entrada sintética | [Recuperação](../reports/recuperacao.md) |

Continuam sem comprovação os periféricos físicos, o controle no GNOME em hardware,
a retirada de um teclado físico, o Windows 11 com dispositivos, o macOS 27.3 e
sua nova permissão, a suspensão e a troca física de monitores. Os
[procedimentos de permissão](permissoes.md) indicam onde conferir cada função.

## Identidade e rotas

| Parte | Onde foi exercitada | Evidência |
|---|---|---|
| Identidade, número de segurança, pareamento e envelopes assinados | Testes de protocolo, duas interfaces em memória e duas janelas instaladas no Xvfb | [Identidade](../crates/identity/tests), [pareamento](../crates/pairing/tests), [sinalização](../crates/signaling-protocol/tests), [telas](../crates/ui/tests) |
| Código e atalho salvo | Linux e macOS no Wi-Fi, janelas simuladas, três visualizações da fonte sintética e nova recusa após revogar | [Ensaio por código](../reports/lan-dupla.md#acesso-por-código-e-computador-salvo) |
| Visualização com entrada negada nos dois computadores | Motor em loopback sem injetor, com monitor e permissões simulados | [Permissões separadas](../crates/engine/tests/motor/visualizar.rs) |
| Gravar, reabrir, substituir e apagar uma identidade de ensaio | Cofres nativos em runners descartáveis de [Linux](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52186759596/job/161376819894), [macOS](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52186759596/job/161376820273) e [Windows](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52186759596/job/161376820278) | [Programa de ensaio](../crates/identity/examples/cofre.rs) e [execução isolada](../ci/cofre.sh) |
| Descoberta e negociação sem sinalizador | Duas séries de 30 tentativas em redes isoladas | [Descoberta](../reports/descoberta.md) |
| Descoberta e controle nos dois sentidos entre Linux e macOS | Duas máquinas pelo Wi-Fi e ponte com Linux virtual sem rota externa. 30 de 30 buscas em até 3 s em cada rede. 100.014 transições no Wi-Fi com entrada e imagem sintéticas | [Prova local](../reports/lan-dupla.md) |
| Seleção de endereço em anúncio com mais de um endereço | Loopback com uma primeira opção incompatível e uma segunda confirmada por TLS | [Regressão do motor](../crates/engine/src/lan.rs) |
| Primeiro controle nos dois sentidos | 12 sessões com duas mesas X11, agentes separados e janelas de destino no Xvfb | [Controle sem internet](../reports/m1-lan.md) e [sessões com e sem imagem no DEB](../reports/instalacao-final.md#controle-com-o-deb-instalado) |
| Troca de papéis, recusas e fim de sessão | Três computadores simulados em processos separados, 100 sessões | [LAN simulada](../reports/lan-sim.md) |
| Transporte | Perda, corte e reordenação em tempo virtual, soquetes em loopback e redes virtuais | [Transporte](../crates/transport/tests), [loopback](../crates/net/tests/loopback.rs) e [internet simulada](../reports/wan-sim.md) |
| Sinalizador e cliente | Serviço local, réplica da borda, concessões e credenciais de relay | [Servidor](../apps/signal/tests), [cliente](../crates/online/tests) |
| Modo online no aplicativo | [Duas janelas instaladas do DEB por HTTPS, em rota direta e por coturn](../reports/instalacao-final.md#controle-com-o-deb-e-o-sinalizador), dois motores em loopback, entrada e vídeo sintéticos, rotas direta e por relay, cancelamento, renovação e expiração | [Motor](../crates/engine/tests/motor/internet.rs), [telas](../crates/ui/tests/telas/internet.rs), [guia online](suporte-online.md) |
| Preparação e retirada de uma rota | Binário local, inventários fictícios e roteador simulado | [Piloto](../reports/piloto-online.md) e [roteiro de implantação](../ops/deploy-signal.md) |
| Privacidade e revogação durante o uso | Revisão de código e regressões com imagem e internet ligadas | [Revisão](../reports/revisao-seguranca.md) |

Faltam o controle macOS e Linux com periféricos físicos em rede sem internet,
a implantação de uma rota externa, o ensaio da retirada nessa
infraestrutura, um relay contratado e duas operadoras independentes. Uma sessão
em loopback não demonstra latência nem alcance na internet pública.

## Imagem, desempenho e entrega

| Parte | Onde foi exercitada | Evidência |
|---|---|---|
| Solicitação, escolha, consentimento, recusa e fim | Captura e codificadores simulados, motores e protocolo da sessão | [Imagem no motor](../crates/engine/tests/motor/imagem.rs) e [regras de vídeo](video.md) |
| Captura e codificação nativas | Tela virtual do macOS, seletor no Windows Server, seletor do GNOME virtual e fonte sintética com PipeWire e GStreamer no Ubuntu | [macOS](../reports/video-mac.md), [Windows](../reports/video-win.md), [Linux](../reports/video-linux.md) |
| Abrir vídeo produzido por outro sistema | Clipes H.264 de 12 quadros numerados de cada origem | [Arquivos da prova](../fixtures/video), [decodificadores](../reports/m2-video-lan.md) |
| Desenho da janela, rotação, escalas e ponteiro | Imagens sintéticas, renderização por software ou em GPU virtual | [Visor](../crates/ui/src/viewer.rs), [coordenadas](../tests/coordinates) |
| Início, temas e movimento | Bancada gráfica no macOS arm64, com dados fictícios. No Linux em Xvfb com rede isolada, a janela instalada preservou Reduzir movimento ao reabrir. A gravação usa relógio simulado. Fluidez em monitores físicos e a nova aparência no Windows continuam sem verificação | [Avaliação da tela anterior](../reports/ux-motion.json), [quadros e interação](../crates/ui/tests/telas/desenho.rs), [movimento reduzido](../crates/ui/src/motion.rs) |
| Redução e retomada da qualidade, prioridade da entrada | Filas com vazão controlada e relógio virtual | [Congestionamento](../reports/congestionamento.md) |
| Latência, consumo e duração | Simulações e VM, da geração de uma cena à decodificação e à leitura do visor virtual | [Entrada](../reports/benchmark-input.md), [vídeo](../reports/benchmark-video.md), [método](medicao.md) |
| Compilação e empacotamento | Instalação, diagnóstico, abertura e remoção do MSI no Windows Server 2025, do PKG no macOS 26 e do DEB no Ubuntu 26.04 | [Compilação](build.md), [instalação](../reports/instalacao-final.md), [avisos](../packaging/README.md) |

A autorização permanente do monitor principal no macOS ainda não foi confirmada
com uma captura física. Também falta validar a nova instalação no Windows e a
atualização de um perfil anterior com dados reais. A prova dos cofres nativos
na tabela de identidade corresponde ao programa de ensaio opcional.

Faltam a janela em monitores reais, a escolha assistida da fonte nos três sistemas,
os testes de aceleradores e energia e a medida calibrada da captura até a
apresentação em outra máquina. Os resultados virtuais estão separados dos
físicos na [matriz consolidada](../reports/matriz-final.csv). A
[decisão de entrega](../reports/decisao-final.md) reúne os impedimentos para
publicar uma versão. A ordem dos próximos ensaios está no [roadmap](../ROADMAP.md).
