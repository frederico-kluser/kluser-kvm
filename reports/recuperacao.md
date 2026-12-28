# Recuperação após uma falha

Em 27 de dezembro de 2026, 400 sessões consecutivas terminaram com a tecla aplicada por B
solta exatamente uma vez. Depois de cada falha, os dois computadores voltaram a aceitar
entrada local. Nenhum reiniciou o controle sozinho.

## Do instante da falha à soltura no aplicativo simulado de B

| Falha ou comando | Sessões | p50 | p95 | p99 | Acima de 750 ms |
|---|---:|---:|---:|---:|---:|
| Corte do tráfego no relay UDP | 100 | 490,036 ms | 494,770 ms | 497,880 ms | 0 |
| Janela de A deixa de dar sinais de vida | 100 | 585,714 ms | 612,961 ms | 626,507 ms | 0 |
| Processo de B bloqueado ao mover o ponteiro | 100 | 641,312 ms | 660,105 ms | 664,013 ms | 0 |
| Tecla de saída em A | 100 | 2,126 ms | 3,786 ms | 4,376 ms | 0 |

O ensaio de processo travado expôs um problema no prazo. Em cinco rodadas preliminares
a limpeza excedeu 750 ms nas cinco. Esperar 250 ms depois de detectar 500 ms de silêncio
consumia todo o tempo de recuperação. O vigia agora espera mais 100 ms e chama o encerramento
forçado. O auxiliar que assume recebe a lista do que o anterior deixou pressionado.

## O que foi medido

- Ubuntu 26.04 arm64 em VM descartável, cinco CPUs virtuais. Compilação de teste, um cenário
  de cada vez, um relógio monotônico. O teste usou duas instâncias do motor, rede de loopback
  e, no corte de tráfego, sinalizador e TURN de laboratório. A interrupção acontece depois
  de o aplicativo de B confirmar a descida da tecla.
- Os dispositivos são simulados. Os auxiliares usam o código do agente em threads com pipes.
  Ao acionar o encerramento forçado, a bancada invalida os dispositivos do auxiliar e fecha
  seu canal. O teste exige a limpeza mesmo sem evento de encerramento desse auxiliar.
- O coletor consulta a cada 2 ms. Os percentis abrangem todas as 100 observações de cada
  cenário, sem arredondar antes de ordenar e sem descontar a consulta. Não há semente
  aleatória de carga. Uma compilação foi iniciada na VM durante a parte final.
- A medida termina ao observar a soltura remota. Ela não mede a decisão local de F8,
  o instante exato da interrupção da admissão em A ou a latência de dispositivos físicos.
  O perfil B4 completo de [medição](../docs/medicao.md) continua pendente.

## Reprodução

```sh
cargo test --locked -p kkvm-engine --test motor recuperacao:: -- --ignored --nocapture --test-threads=1
```

O padrão é 100 rodadas por cenário. Para uma verificação curta, use `KKVM_AMOSTRAS=3`.
