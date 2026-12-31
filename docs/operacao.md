# Operar e demonstrar o Kluser KVM

Use a [compilação de teste](instalar.md) em ambientes dedicados. A controla e B
recebe. Mantenha acesso local aos dois lados. A demonstração automática abaixo
usa apenas periféricos virtuais e cenas de teste.

## Roteiro em uma VM Linux descartável

Comece com Ubuntu 26.04 e a [preparação da compilação](build.md). Execute os
programas de teste como usuário comum, sem encaminhar dispositivos, monitor,
cofre ou barramento da máquina hospedeira. Os comandos partem da raiz do projeto.
A variável `KKVM_VM_DESCARTAVEL` declara onde o comando está rodando. Ela
não cria uma VM nem isola o computador por conta própria.

Para incluir a instalação e os botões do painel nesse percurso, execute também
o [ensaio do pacote](instalar.md#ensaio-automático) em uma VM limpa. Ele
compara o código das duas janelas, ativa o controle com a imagem de teste e
inverte os papéis sem vídeo. Depois usa o sinalizador em uma rede privada,
com entrada por HTTPS, convite, imagem, saída e soltura. Na última sessão,
confere **Usar só relay** com a rota direta bloqueada. Confira o
[resultado de cada etapa](../reports/instalacao-final.md#controle-com-o-deb-instalado).

### 1. Controlar e trocar os papéis

```sh
cargo build --locked -p kkvm-agent-app -p kkvm-lab-window
cargo test --locked -p kkvm-lan-sim --test sessoes --no-run
KKVM_VM_DESCARTAVEL=1 timeout 90 cargo test --locked -p kkvm-lan-sim \
  --test sessoes duas_mesas_x11 -- --ignored --nocapture
```

Confirme que o teste executou e passou. Ele cria dois servidores X privados.
Compara o número nas telas, aceita o convite, ensaia a saída e verifica o
movimento e a digitação na janela de laboratório. A saída com uma tecla ainda
pressionada precisa soltá-la no destino. O caminho inverso exige outro convite.
O [relatório da primeira sessão](../reports/m1-lan.md) separa as verificações
de interface das verificações na janela de destino.

### 2. Acompanhar a imagem

```sh
KKVM_VM_DESCARTAVEL=1 ci/imagem-linux.sh
cargo test --locked -p kkvm-engine --test motor imagem::
KKVM_VM_DESCARTAVEL=1 KKVM_PERFIL_VIDEO=curto KKVM_SUPERFICIE=1 \
  LP_NUM_THREADS=2 VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json \
  ci/imagem-linux.sh
```

A primeira prova usa uma fonte sintética e verifica o processo de vídeo, inclusive
o cancelamento. A segunda exercita a negociação e o encerramento entre motores.
A terceira desenha o visor em uma superfície virtual do Mesa e confere a
numeração dos quadros. Use o caminho do driver Vulkan de software da VM.
Aguarde a compilação em modo otimizado e confira que houve leituras úteis
do visor. Os [limites do ensaio de vídeo](../reports/m2-video-lan.md) explicam
por que a decodificação e a leitura da superfície não medem o tempo até o
monitor.

### 3. Usar o modo online em loopback

```sh
cargo test --locked -p kkvm-ui --test telas convite_online_com_imagem
cargo test --locked -p kkvm-engine --test motor internet:: -- --include-ignored --test-threads=1
```

A bancada abre o sinalizador localmente. Confira o aceite da imagem, a recusa,
a interrupção de uma sessão, a rota forçada por relay e a falha quando esse relay
falta. O teste de renovação usa o relógio real. Depois de perder o sinalizador,
o controle deve parar dentro da autorização vigente, mesmo com o canal direto
ainda funcionando. O [ensaio de redes simuladas](../reports/wan-sim.md) cobre
outras topologias, incluindo a renovação da reserva do relay.

### 4. Interromper cada componente

```sh
cargo test --locked -p kkvm-engine --test motor recuperacao:: \
  -- --ignored --nocapture --test-threads=1
```

Confira as contagens por cenário no [relatório de recuperação](../reports/recuperacao.md).
Falha na soltura, retomada espontânea ou saída que depende da interface bloqueiam a
demonstração. Encerre os processos de teste e descarte a VM ao terminar.

## Duas máquinas na mesma rede com entrada sintética

Use dois sistemas Unix compatíveis, como Linux e macOS, cada um com
sua compilação da mesma revisão. A bancada abre as telas do aplicativo em memória e usa os
agentes de ensaio. O teclado, o mouse, a imagem e os aplicativos de destino
são simulados. Nenhuma janela ganha foco no sistema. As identidades são
temporárias. Cada rodada de recepção anuncia um apelido de teste por mDNS
na interface indicada. Execute somente em uma rede onde isso é autorizado.

Compile os dois programas da bancada em cada máquina. Na que conduz o ensaio,
prepare também o teste. Use uma conta comum, com o SSH previamente validado
por chave e encaminhamento remoto restrito ao loopback (`GatewayPorts no`).
O SSH conduz os cliques e a conferência do agente simulado. O produto abre
seus próprios soquetes na LAN, sem sinalizador. As regras de
[firewall](firewall.md) se aplicam. Neste ensaio a própria porta TCP de
negociação é sorteada a cada convite.

```sh
# Em ambas as máquinas
cargo build --locked -p kkvm-lan-sim --bins

# Na máquina que conduz o ensaio
cargo test --locked -p kkvm-lan-sim --test sessoes --no-run
export KKVM_REDE=wlan0 KKVM_REDE_REMOTA=en1
export KKVM_SSH=kvm.example.com
export KKVM_BIN_REMOTO=/opt/kluser-kvm/target/debug
cargo test --locked -p kkvm-lan-sim --test sessoes -- --ignored --exact rede::controle_nos_dois_sentidos --nocapture
cargo test --locked -p kkvm-lan-sim --test sessoes -- --ignored --exact rede::trinta_descobertas --nocapture
cargo test --locked -p kkvm-lan-sim --test sessoes -- --ignored --exact rede::cem_mil_transicoes --nocapture
cargo test --locked -p kkvm-lan-sim --test sessoes -- --ignored --exact rede::codigo_local --nocapture
cargo test --locked -p kkvm-lan-sim --test sessoes -- --ignored --exact rede::acesso_direto --nocapture
```

Substitua os exemplos pelos nomes das interfaces, pelo alias SSH e pelo
caminho absoluto da pasta remota que contém os dois executáveis. Use nomes
e caminhos sem espaços. Confira que cada comando executou **um teste**.
O primeiro usa a busca por endereço. O segundo alterna 30 descobertas mDNS
e exige pelo menos 29 em até 3 s. O terceiro exige multicast e leva vários
minutos. Cada sessão confere as transições em ordem e a soltura no destino.
O quarto parte da tela inicial e testa uma visualização por código, uma pelo atalho
salvo e outra pelo mesmo código. O quinto espera 125 segundos entre duas sessões
descobertas por mDNS. Ambos revogam a autorização e verificam a recusa seguinte.
Uma falha na descoberta com a conexão por endereço funcionando indica que
vale conferir o multicast no ponto de acesso.

Consulte os [resultados e limites da prova](../reports/lan-dupla.md).
Para usar teclado e mouse físicos, siga o roteiro acompanhado abaixo.

## Uso acompanhado em uma bancada autorizada

1. Confira a [compatibilidade](compatibilidade.md), o diagnóstico e as
   [permissões](permissoes.md) de cada lado. Abra a janela de ensaio em B e
   deixe as duas telas à vista. Escolha uma tecla de saída que esteja disponível.
2. Comece [na rede local](suporte-lan.md) sem imagem. Confirme o número inteiro
   nos dois lados. Se houver divergência, recuse. Confira a identidade antes de
   permitir cada convite. Ensaie a tecla de saída e só então inicie o controle.
3. Termine com a tecla ensaiada. Confira o uso local nos dois computadores.
   Inverta os papéis e repita. Para compartilhar, faça um novo pedido com
   **Pedir também a imagem da tela** e selecione apenas o monitor de ensaio.
4. Pare o vídeo. Confira que não reaparece sozinho. Encerre a sessão, feche a
   recepção e confirme que a janela de destino responde ao teclado local.
5. Para um ensaio externo autorizado, siga o [guia de internet](suporte-online.md).
   Registre o tipo de rota efetiva. Uma sessão direta não comprova a operação
   por relay. Pare a visibilidade e saia do servidor nas duas pontas.

## Se algo sair do esperado

Acione a tecla de saída local. Se a interface responder, use também **Encerrar**.
No destino, interrompa o controle pelo botão ou pelo atalho que o sistema
disponibilizar. Confira que a entrada voltou ao uso local antes de tentar de novo.
Um controle que voltou sozinho ou que deixou uma tecla pressionada precisa de
investigação antes de repetir o ensaio.

Registre versões, cenário, ponto de observação, contagens e percentis. Preserve
apenas o que o [guia de dados](dados-permitidos.md) permite. Para uma possível
falha de segurança, use o [canal de comunicação privada](../SECURITY.md).
Consulte a [decisão de entrega](../reports/decisao-final.md) antes de distribuir
qualquer compilação.
