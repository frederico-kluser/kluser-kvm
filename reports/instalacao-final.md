# Instalação da compilação de teste

As verificações usam os binários gerados a partir do repositório. Os pacotes
ainda não têm assinatura de distribuição nem canal público. O número interno
`0.0.0` vem dos arquivos de versão da automação. Um pacote local com esse número
não identifica uma versão publicada.

## Medições de desenvolvimento

As primeiras compilações de desenvolvimento e as execuções do CI em
dezembro de 2026 usaram Rust 1.98.1.
A tabela registra os bytes dos programas **como entraram no pacote**.
O tempo mede o Cargo em modo otimizado. Montar o instalador, gerar avisos e
conferir a instalação são etapas adicionais. Os três runners mediram a mesma
revisão [`0db260b`](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52206213883).
As execuções usaram o cache normal do CI.

| Ambiente | Cargo | Painel | Agente de entrada | Processo de vídeo | Pacote |
|---|---:|---:|---:|---:|---:|
| macOS, Apple Silicon, montagem local | 216,1 s | 23.739.832 | 851.344 | integrado ao painel | 10.977.094, PKG |
| [macOS 26, runner arm64](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52206213883/job/161441737949) | 252,4 s | 23.740.136 | 851.440 | integrado ao painel | 10.997.005, PKG |
| Ubuntu 26.04, VM arm64 | 507,7 s | 43.745.656 | 5.531.080 | 4.445.840 | 12.575.920, DEB |
| [Ubuntu 26.04, runner x64](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52206213883/job/161441737628) | 330,2 s | 46.600.736 | 5.653.768 | 4.518.120 | 13.446.032, DEB |
| [Windows Server 2025, runner x64](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52206213883/job/161441737943) | 505,9 s | 29.717.504 | 605.696 | 401.408 | 12.529.664, MSI |

- Na montagem local do macOS, antes de `strip`, painel e agente ocupavam 29.803.832 e 1.111.280 bytes.
  O pacote recebeu assinatura local do aplicativo. Expandimos o PKG e consultamos
  a versão na cópia extraída, sem instalar na máquina de desenvolvimento.
- No runner macOS, o instalador levou os avisos de 314 dependências. A validação
  da assinatura local, a abertura e o fechamento do painel, o diagnóstico, a
  conferência da versão e a remoção do aplicativo e do recibo passaram.
- Na VM Linux, a montagem do pacote reutilizou a compilação medida acima. O
  resultado passou pela instalação, pelo diagnóstico com Xvfb e pela remoção.
- No Ubuntu x64, o DEB incluiu os avisos de 429 dependências. A instalação,
  o diagnóstico, o vídeo sintético, a operação nos dois sentidos em duas janelas
  instaladas, a sessão direta por HTTPS com vídeo e a remoção passaram no mesmo runner.
- No Windows Server, o MSI incluiu os avisos de 317 dependências. O teste
  localizou o atalho no menu Iniciar e confirmou a versão, os dois auxiliares,
  os codecs, o diagnóstico, a abertura e o fechamento do painel. O Windows
  Installer removeu a pasta da instalação e o atalho.
- Os tamanhos e tempos pertencem a essas compilações intermediárias. Otimização,
  arquitetura, revisões do código e reutilização do cache alteram os valores.

## Critérios do ensaio automático

O [montador](../ci/pacote.py) confere a arquitetura, usa o arquivo de
dependências fixado e procura caminhos locais nos executáveis. O
[gerador de avisos](../ci/avisos.py) percorre as dependências da plataforma.
A inspeção inclui os textos das fontes embutidas, os avisos do Rust e as
licenças do projeto. O [guia de instalação](../docs/instalar.md) descreve
as permissões e o procedimento em uma VM sem cópia anterior.

O ensaio exige que cada auxiliar esteja no lugar esperado, que o diagnóstico
termine, que a janela instalada abra e aceite ser fechada e que o programa
possa ser removido. O usuário do teste não compartilha sua sessão gráfica com
a máquina de desenvolvimento. A prova de controle é restrita às mesas virtuais do Linux.

## Controle com o DEB instalado

Na VM Ubuntu arm64, os dois processos `/usr/bin/kluser-kvm` usaram o mesmo
pacote e diretórios de dados, cofres, servidores Xvfb, barramentos D-Bus e redes
distintos. Somente um cabo virtual unia as duas redes. Cada programa rodou
sem privilégios e abriu o agente da sua instalação. A bancada atuou sobre os
botões das janelas pela interface de acessibilidade AT-SPI.

1. As duas pontas selecionaram a rede virtual. B ficou visível e A procurou na
   rede. As janelas exibiram os mesmos doze grupos de cinco dígitos antes
   da confirmação nas duas pontas.
2. Cada direção do controle exigiu um convite, um aceite e um ensaio de F8.
   A janela de controle recebeu o foco antes da ativação.
3. A janela de ensaio no destino recebeu o modificador, a letra maiúscula,
   a soltura da letra e o clique direito na ordem esperada. A saída local
   soltou o modificador no destino antes da soltura na origem. A próxima
   tecla local chegou à janela de ensaio de cada lado.
4. Os papéis foram invertidos na mesma instalação. As duas sessões passaram,
   as janelas aceitaram o fechamento e a remoção do DEB liberou os locais de
   instalação.

Na primeira série o vídeo ficou desligado nas duas direções. Em seguida,
repetimos o percurso completo quatro vezes com imagem na ida e sem imagem
na volta. As oito sessões passaram. A pediu o vídeo e B autorizou o envio.
Um portal de teste ofereceu uma fonte sintética em um PipeWire privado.
Conferimos no painel que a recepção começou, que o visor apareceu só com
permissão e que ele fechou ao sair. Não houve captura do computador hospedeiro.
O [teste do instalador](../ci/pacote.py) também exercita separadamente
o processo de vídeo do pacote.
A [bancada das janelas instaladas](../ci/janela-linux.py) recebe só os
dispositivos do Xvfb. Os números de confirmação passam em memória e não
aparecem no relatório.

## Controle com o DEB e o sinalizador

Em quatro execuções na VM Ubuntu arm64, a bancada criou novos diretórios,
cofres, redes e servidores X para repetir o pareamento. Depois abriu a aba
**Internet**. As duas pessoas simuladas acionaram **Copiar chave pública**.
O sinalizador local cadastrou as chaves e permitiu o par. Cada janela usou
uma origem HTTPS e um código de uso único diferente. O serviço só ficou
visível após a ação de B. A rota direta, a autorização da imagem, o visor,
a entrega de entrada, F8, a soltura em B e a volta da entrada local passaram
nas quatro sessões. O mesmo DEB também passou em oito sessões locais,
quatro por sentido. Ao fim, a VM removeu o pacote.

O [formulário de teste](../ci/borda-linux.py) usou dois códigos aleatórios.
A geração pelo aplicativo autenticador e a validação do relógio ficam para
o ensaio da borda de destino. A autoridade certificadora descartável valeu
só nos processos da bancada. Cada janela viu o cabo virtual como Ethernet
em um espaço de montagem privado. Assim a montagem reproduziu uma interface
que o aplicativo aceita para a internet, preservando o filtro de VPNs e
placas virtuais. O tráfego ficou no cabo entre as duas redes da VM. As
[provas com NAT e relay](wan-sim.md) usam uma bancada separada.

Em uma nova série, fizemos três ciclos com quatro sessões por ciclo. As
12 passaram. Repetimos a ida e a volta locais e a sessão por HTTPS em rota
direta, e acrescentamos a sessão com **Usar só relay**. A partir do pareamento,
as regras de `nftables` na rede de A bloquearam todo UDP de entrada e saída
exceto com a porta do coturn. O HTTPS continuou em TCP. O
[sinalizador de ensaio](../apps/signal/examples/relay-deb.rs) usa o mesmo
serviço com um provedor local, que emitiu exatamente duas credenciais.
As duas janelas indicaram **Internet · relay UDP**, e a imagem, o controle,
a tecla de saída e a soltura no destino passaram. A bancada destrói o
coturn e as contas com a sessão. A prova não cobre a revogação de uma
credencial junto ao provedor externo.

Repetimos o ciclo completo no [runner Ubuntu x64](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52209828589/job/161450918688),
já com a prova de relay incluída no CI. As quatro sessões e a remoção
passaram. O Cargo levou 414,6 s e o DEB tinha 13.446.264 bytes. Os três
executáveis mantiveram os tamanhos da [primeira série de medições](#medições-de-desenvolvimento).

## Para aceitar uma candidata

Falta repetir os procedimentos com os artefatos exatos da candidata, em
ambientes de destino, com verificação da procedência de cada instalador e
instalação assistida. Conferir atualização, revogação das permissões, remoção
e persistência intencional dos dados da pessoa. Registrar revisão do código,
versão do sistema, arquitetura, tempo, tamanho, resultado e motivo de eventual
falha. A [decisão de entrega](decisao-final.md) depende também das provas de uso.
