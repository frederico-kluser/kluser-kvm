# Decisão de entrega

**Continuar em laboratório. Publicação e implantação pendentes.** Já é possível
demonstrar o controle nos dois sentidos, o retorno de imagem e o modo online em
ambientes isolados. A validação dos dispositivos, das rotas externas e dos
instaladores de distribuição exige outra etapa.

## O que sustenta a decisão

| Pergunta | Resultado observado | Condição para avançar |
|---|---|---|
| O controle exige as decisões das duas pessoas e termina com a saída? | [Linux e macOS no Wi-Fi](lan-dupla.md), [duas mesas X11](m1-lan.md), [cem sessões](lan-sim.md) e [400 interrupções](recuperacao.md) com entrada sintética | Repetir com teclado e mouse dedicados, inclusive com teclas mantidas, retirada do dispositivo e bloqueio da sessão |
| A imagem pode ser pedida, recusada e encerrada? | [Fluxo entre motores e amostras nativas](m2-video-lan.md) e [ensaio contínuo de duas horas](benchmark-video.md) | Escolha explícita, movimento e latência até a apresentação em dois monitores reais. Conferir troca e perda da fonte |
| Está comprovado o desempenho pretendido? | [Entrada](benchmark-input.md), [vídeo](benchmark-video.md) e [congestionamento](congestionamento.md) delimitam os pontos medidos e as exceções | Verificar B1 a B8 com a [calibração prevista](../docs/medicao.md) e registrar toda condição fora dos limites |
| A sessão online termina ao perder a autorização? | [Ensaios do motor](../crates/engine/tests/motor/internet.rs), [redes virtuais](wan-sim.md) e [revisão de segurança](revisao-seguranca.md) | Validar a implantação autorizada e sua retirada, o relay contratado e redes independentes |
| Uma pessoa pode instalar a candidata e voltar à situação anterior? | [Pacotes de teste](instalacao-final.md) e [instruções por sistema](../docs/instalar.md) | Provar a instalação, atualização e remoção dos artefatos identificados da candidata nos sistemas de destino |

A [matriz](matriz-final.csv) mantém 50 combinações locais e 100 pela internet
pendentes de hardware. Falta de evidência é diferente de falha observada. Os
ensaios virtuais e os testes no Wi-Fi com entrada sintética têm registros separados.
A série de vídeo na VM, por exemplo, completou duas horas em 360p30. Na
série de movimento com fonte a 1080p60, a frequência recebida caiu para
cerca de 30 quadros por segundo em parte da medição. A [matriz de rede
local](lan-matrix.csv) registra o objetivo de manter 1080p60 como reprovado
na VM.

## Ordem de validação da candidata

1. Em uma bancada autorizada, começar pelo controle macOS e Linux sem internet,
   sem imagem e nos dois sentidos. Confirmar a tecla de saída, a soltura e a
   ausência de retomada automática. Seguir o [roteiro de operação](../docs/operacao.md).
2. Repetir a demonstração com imagem, em cada combinação a oferecer. Registrar
   os resultados por papel, sistema, rota e opção de tela. Publicar como
   compatíveis somente as combinações que passarem nos critérios correspondentes.
3. Antes de ligar uma rota externa, ensaiar a volta atrás com o inventário real
   aprovado. Confirmar a ausência de alteração nas demais rotas. O
   [ensaio de loopback](piloto-online.md) não alterou infraestrutura.
4. Rever as falhas e os resultados inconclusivos, a [compatibilidade](../docs/compatibilidade.md)
   e os pacotes da revisão exata. Atualizar este parecer antes de aprovar uma versão.
   A automação de versões permanece separada da integração de código.
