# Descoberta de pares

A [medição no Wi-Fi entre Linux e macOS](lan-dupla.md#descoberta-mdns)
abrange a identificação do par pelas telas do aplicativo. As séries abaixo
medem a resolução do anúncio em redes virtuais.

Em 27 de dezembro de 2026 a VM Ubuntu 26.04 arm64 executou 30 rodadas, alternando
as duas pontas. As 30 encontraram o par correto em até 3 segundos. A meta de 95%
foi atingida nessa rede virtual.

| Ubuntu 26.04 | Tentativas | Em até 3 s | p50 | p95 | p99 |
|---|---:|---:|---:|---:|---:|
| VM arm64 | 30 | 30 | 5 ms | 1.106 ms | 1.125 ms |
| [Runner x86_64](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52186759596/job/161376819894) | 30 | 30 | 8 ms | 1.116 ms | 1.117 ms |

Cada rodada cria dois processos novos em espaços de rede distintos, ligados por um par
Ethernet virtual sem rota de saída. Depois de as duas interfaces ficarem ativas, o relógio
monotônico começa antes de criar o primeiro processo e para quando o segundo termina
de confirmar nome, versão, modo de recepção, endereço e porta. A porta muda toda vez
para descartar respostas anteriores. Foram usados o anúncio e a procura mDNS do produto.
Nenhuma tentativa foi descartada. O tempo inclui iniciar os processos e observar o fim da busca.

```sh
cargo build --locked -p kkvm-discovery --example medir
sudo KKVM_VM_DESCARTAVEL=1 ci/descoberta.sh
```

Use somente uma VM Linux descartável com `iproute2` e Python 3. O script remove as redes
ao sair. A conexão virtual não inclui roteador Wi-Fi, isolamento de clientes ou firewall físico.
