# Entrada durante o congestionamento

Em 27 de dezembro de 2026 os oito testes curtos de `congestionamento.rs` passaram. Sete cobrem
dez cenas e 38 fases com vídeo, cada uma repetida sem vídeo. O teste usa o transporte WebRTC, a política de
qualidade, a numeração da entrada e os pulsos do produto. A rede, a imagem, o codec, as teclas, o
mouse de 1.000 Hz e o relógio são simulados. Não houve captura física.

- Nenhuma sessão perdeu a confirmação de entrada. Cada fase teve no máximo oito mudanças de
  qualidade e cinco freadas. Os limites do teste são nove e seis, respectivamente.
- Nos oito segundos finais de cada fase, o maior acréscimo observado no p95 foi de 18,3 ms no
  movimento e 14,2 ms nas teclas, contra o limite de 30 ms. Ambos ocorreram a 4 Mbit/s com
  os dois sentidos compartilhando a banda.
- Na volta a 20 Mbit/s, as cenas terminaram em 1080p60, exceto a de 3% de perda, que
  chegou a 1080p30. A 1 Mbit/s houve pausas e
  congelamentos de vários segundos. A coluna de qualidade informa o estado final. A cadência
  e o maior congelamento mostram quanto da imagem chegou durante o caminho.
- As colunas de idade, fila, movimento e teclas mostram o p95 da parte estável. Os piores
  tempos incluem as transições. As colunas de dados medem os dois sentidos da via de dados.

O teste de idade dos quadros mantém a banda em 20 Mbit/s. Atrasar a imagem em 300 ms reduziu a qualidade
de 1080p60 para 720p30. Aos 800 ms o envio pausou. Ao normalizar o atraso, voltaram os quadros
e a qualidade máxima em até 20 segundos. Em outro teste, com soquetes de verdade em loopback,
o motor confirmou a retomada dos quadros e dos cliques. Nesse caso a banda estimada varia com a
carga da máquina.

O teste com 1% de perda [terminou em 900p30 no Windows](https://github.com/frederico-kluser/kluser-kvm/actions/runs/52172659591/job/161331275536)
durante o desenvolvimento. Duas regressões em `crates/media/tests/adaptacao.rs` cobrem a
procura de banda. Uma estimativa que oscila perto do limite não pode adiar indefinidamente
a próxima medida. O orçamento para subir a partir de 720p considera a reserva da entrada e
arredonda para cima. A fila e a perda continuam tendo prioridade.

## Saturação do Wi-Fi

A bancada repetiu o mesmo trajeto com as sementes de 1 a 360. São dois sentidos na mesma
banda, com 2 ms por sentido e variação de 2 ms. Cada sessão passa por 20, 4 e 1 Mbit/s
durante 20 segundos em cada fase e volta a 20 Mbit/s durante 40 segundos. A referência
de cada semente faz o mesmo trajeto sem imagem.

No primeiro ensaio com 120 sementes, sete passaram do limite de 30 ms. Na
semente 108, a entrada deixou de progredir 2,401 s depois da queda para 1 Mbit/s.
A primeira correção resolveu os oito casos. Em mais 240 sementes, houve duas
novas falhas. Na 222, o vídeo aumentou o p95 das teclas em 33,137 ms. Na 300,
a sessão terminou depois de 1,407 s a 1 Mbit/s, enquanto a fila ainda diminuía.

As três sementes com falhas distintas entraram na suíte curta. O controlador
[reduz a taxa mais cedo em caminhos curtos](../docs/adr/rtc.md#prioridade-da-entrada)
e mede o escoamento da fila a partir das respostas posteriores à freada.

Os 360 pares chegaram ao fim. Nas 1.440 fases, o maior aumento no p95 foi
26,052 ms para movimento e 20,773 ms para teclas. Houve no máximo oito mudanças de
qualidade e cinco freadas por fase. A 1 Mbit/s, as 360 sessões terminaram a fase com
imagem pausada. As 360 voltaram a 1080p60 no fim. Os acréscimos usam a diferença
antes do arredondamento das tabelas e valem para a parte estável de cada fase.

## Reprodução

Use um arquivo novo, pois cada cena acrescenta uma tabela. Execute a partir da raiz.

```sh
resultado=$(mktemp)
KKVM_RELATORIO="$resultado" cargo test --locked -p kkvm-transport --test congestionamento -- --test-threads=1
cat "$resultado"
cargo test --locked --release -p kkvm-transport --test congestionamento saturacao_no_wifi -- --ignored --nocapture
```

## Medidas em tempo virtual

### Wi-Fi com a fila saturada

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 60 | 26.1 ms | 10.9 ms | 13.3 ms | 3.9 ms | 13.9 ms | 4.0 ms | 23 ms | 26 ms | 17 ms | 415 ms | 0 | 745 + 443 kbit/s | 657 + 255 kbit/s |
| 4 Mbit/s | 900p30 | 5.1 s | 3 | 2 | 30 | 40.3 ms | 14.5 ms | 21.1 ms | 4.1 ms | 15.7 ms | 4.1 ms | 201 ms | 206 ms | 202 ms | 468 ms | 71 | 167 + 101 kbit/s | 657 + 255 kbit/s |
| 1 Mbit/s | pausada | 16.5 s | 8 | 5 | 1 | 85.5 ms | 4.4 ms | 12.4 ms | 10.4 ms | 6.7 ms | 5.0 ms | 205 ms | 215 ms | 189 ms | 8338 ms | 5 | 151 + 87 kbit/s | 165 + 87 kbit/s |
| 20 Mbit/s | 1080p60 | 18.6 s | 4 | 0 | 60 | 32.9 ms | 10.7 ms | 17.6 ms | 3.9 ms | 14.0 ms | 3.9 ms | 15 ms | 24 ms | 16 ms | 5341 ms | 0 | 334 + 156 kbit/s | 615 + 240 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s — freada em 0.15 s, 1080p30 em 0.52 s, freada em 0.67 s, 720p30 em 1.02 s, 900p30 em 5.10 s

1 Mbit/s — freada em 0.17 s, 720p30 em 0.82 s, freada em 0.92 s, pausada em 1.12 s, 720p30 em 3.12 s, freada em 3.30 s, pausada em 3.62 s, 720p30 em 7.62 s, freada em 7.77 s, pausada em 8.12 s, 720p30 em 16.12 s, freada em 16.27 s, pausada em 16.52 s

20 Mbit/s — 720p30 em 1.62 s, 900p30 em 3.65 s, 1080p30 em 5.67 s, 1080p60 em 18.57 s

### Wi-Fi com atraso nas teclas

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 60 | 26.5 ms | 11.1 ms | 13.5 ms | 3.9 ms | 14.8 ms | 3.9 ms | 18 ms | 21 ms | 20 ms | 59 ms | 0 | 743 + 443 kbit/s | 658 + 256 kbit/s |
| 4 Mbit/s | 900p30 | 5.9 s | 3 | 2 | 30 | 41.6 ms | 15.8 ms | 22.3 ms | 4.0 ms | 18.1 ms | 4.1 ms | 201 ms | 208 ms | 207 ms | 523 ms | 82 | 162 + 101 kbit/s | 657 + 255 kbit/s |
| 1 Mbit/s | pausada | 16.0 s | 8 | 5 | 0 | 93.2 ms | 3.6 ms | 11.7 ms | 10.6 ms | 6.6 ms | 5.2 ms | 90 ms | 96 ms | 92 ms | 8263 ms | 0 | 146 + 84 kbit/s | 156 + 83 kbit/s |
| 20 Mbit/s | 1080p60 | 18.1 s | 4 | 0 | 60 | 32.1 ms | 9.8 ms | 16.9 ms | 3.9 ms | 12.6 ms | 3.9 ms | 14 ms | 23 ms | 16 ms | 5500 ms | 0 | 321 + 149 kbit/s | 630 + 245 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s — freada em 0.15 s, 1080p30 em 0.52 s, freada em 0.67 s, 720p30 em 0.92 s, 900p30 em 5.92 s

1 Mbit/s — freada em 0.15 s, 720p30 em 0.42 s, freada em 0.57 s, pausada em 0.82 s, 720p30 em 2.82 s, freada em 2.95 s, pausada em 3.22 s, 720p30 em 7.22 s, freada em 7.37 s, pausada em 7.62 s, 720p30 em 15.62 s, freada em 15.72 s, pausada em 16.02 s

20 Mbit/s — 720p30 em 1.22 s, 900p30 em 3.25 s, 1080p30 em 5.27 s, 1080p60 em 18.10 s

### Wi-Fi com escoamento demorado

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 60 | 26.4 ms | 11.1 ms | 13.6 ms | 3.9 ms | 13.9 ms | 3.9 ms | 19 ms | 22 ms | 17 ms | 59 ms | 0 | 747 + 444 kbit/s | 657 + 256 kbit/s |
| 4 Mbit/s | 900p30 | 5.6 s | 3 | 2 | 30 | 39.7 ms | 13.9 ms | 20.6 ms | 4.1 ms | 16.6 ms | 4.1 ms | 201 ms | 204 ms | 200 ms | 459 ms | 74 | 165 + 101 kbit/s | 657 + 255 kbit/s |
| 1 Mbit/s | pausada | 16.7 s | 8 | 5 | 0 | 90.1 ms | 3.9 ms | 11.8 ms | 10.7 ms | 6.8 ms | 5.0 ms | 207 ms | 217 ms | 210 ms | 8245 ms | 25 | 156 + 91 kbit/s | 157 + 84 kbit/s |
| 20 Mbit/s | 1080p60 | 18.8 s | 4 | 0 | 60 | 32.0 ms | 9.6 ms | 16.6 ms | 3.9 ms | 12.5 ms | 4.0 ms | 29 ms | 36 ms | 18 ms | 5445 ms | 0 | 359 + 168 kbit/s | 627 + 244 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s — freada em 0.15 s, 1080p30 em 0.52 s, freada em 0.67 s, 720p30 em 1.02 s, 900p30 em 5.60 s

1 Mbit/s — freada em 0.17 s, 720p30 em 1.22 s, freada em 1.40 s, pausada em 1.62 s, 720p30 em 3.62 s, freada em 3.82 s, pausada em 4.02 s, 720p30 em 8.02 s, freada em 8.10 s, pausada em 8.32 s, 720p30 em 16.32 s, freada em 16.42 s, pausada em 16.72 s

20 Mbit/s — 720p30 em 1.87 s, 900p30 em 3.90 s, 1080p30 em 5.90 s, 1080p60 em 18.77 s

### Começo a 2 Mbit/s

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 2 Mbit/s | 720p30 | 12.9 s | 4 | 4 | 27 | 52.2 ms | 17.6 ms | 18.4 ms | 14.1 ms | 12.3 ms | 12.4 ms | 205 ms | 75 ms | 69 ms | 2275 ms | 231 | 192 + 108 kbit/s | 300 + 144 kbit/s |
| 20 Mbit/s | 1080p60 | 13.1 s | 3 | 0 | 60 | 42.0 ms | 10.7 ms | 17.9 ms | 13.7 ms | 11.9 ms | 12.0 ms | 20 ms | 19 ms | 12 ms | 53 ms | 0 | 216 + 116 kbit/s | 294 + 142 kbit/s |

2 Mbit/s — freada em 0.20 s, 900p30 em 0.52 s, freada em 0.77 s, 720p30 em 1.02 s, freada em 8.92 s, freada em 10.67 s, pausada em 10.92 s, 720p30 em 12.92 s

20 Mbit/s — 900p30 em 5.30 s, 1080p30 em 7.30 s, 1080p60 em 13.10 s

### Tela parada

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 4 | 22.1 ms | 0.0 ms | 13.7 ms | 13.7 ms | 12.0 ms | 12.0 ms | 16 ms | 14 ms | 12 ms | 252 ms | 0 | 300 + 145 kbit/s | 300 + 145 kbit/s |
| 4 Mbit/s | 1080p30 | 0.6 s | 1 | 1 | 4 | 31.0 ms | 0.7 ms | 13.9 ms | 13.9 ms | 12.1 ms | 12.1 ms | 99 ms | 14 ms | 12 ms | 369 ms | 0 | 295 + 142 kbit/s | 293 + 142 kbit/s |
| 1 Mbit/s | 720p30 | 0.9 s | 1 | 1 | 4 | 41.5 ms | 10.1 ms | 15.5 ms | 14.6 ms | 12.9 ms | 12.9 ms | 135 ms | 19 ms | 13 ms | 428 ms | 0 | 278 + 136 kbit/s | 288 + 138 kbit/s |
| 20 Mbit/s | 1080p60 | 7.2 s | 3 | 0 | 4 | 22.1 ms | 0.0 ms | 13.7 ms | 13.7 ms | 11.9 ms | 12.0 ms | 9 ms | 15 ms | 12 ms | 251 ms | 0 | 294 + 142 kbit/s | 294 + 142 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s — freada em 0.25 s, 1080p30 em 0.57 s

1 Mbit/s — freada em 0.77 s, 720p30 em 0.92 s

20 Mbit/s — 900p30 em 3.17 s, 1080p30 em 5.20 s, 1080p60 em 7.20 s

### Com 1% de perda

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 57 | 119.2 ms | 10.7 ms | 34.3 ms | 33.8 ms | 29.7 ms | 29.4 ms | 27 ms | 43 ms | 31 ms | 331 ms | 415 | 196 + 129 kbit/s | 202 + 131 kbit/s |
| 4 Mbit/s | 900p30 | 1.2 s | 2 | 1 | 30 | 132.9 ms | 34.7 ms | 34.9 ms | 34.2 ms | 29.8 ms | 30.0 ms | 201 ms | 48 ms | 39 ms | 915 ms | 290 | 177 + 116 kbit/s | 175 + 114 kbit/s |
| 1 Mbit/s | pausada | 12.9 s | 5 | 3 | 3 | 108.1 ms | 11.5 ms | 35.2 ms | 35.2 ms | 30.3 ms | 30.3 ms | 203 ms | 46 ms | 40 ms | 4347 ms | 154 | 175 + 116 kbit/s | 172 + 114 kbit/s |
| 20 Mbit/s | 1080p60 | 21.2 s | 4 | 0 | 58 | 132.2 ms | 10.0 ms | 34.6 ms | 34.3 ms | 29.9 ms | 29.7 ms | 26 ms | 98 ms | 91 ms | 8131 ms | 599 | 177 + 120 kbit/s | 175 + 117 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s — freada em 0.22 s, 1080p30 em 0.65 s, 900p30 em 1.20 s

1 Mbit/s — freada em 0.37 s, pausada em 0.75 s, 720p30 em 2.75 s, freada em 7.72 s, pausada em 8.15 s, 720p30 em 12.15 s, freada em 12.85 s, pausada em 12.95 s

20 Mbit/s — 720p30 em 0.95 s, 900p30 em 13.32 s, 1080p30 em 19.12 s, 1080p60 em 21.22 s

### Com 3% de perda

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 58 | 128.4 ms | 5.9 ms | 34.7 ms | 34.3 ms | 29.8 ms | 29.9 ms | 27 ms | 48 ms | 40 ms | 336 ms | 1046 | 196 + 148 kbit/s | 209 + 164 kbit/s |
| 4 Mbit/s | 900p30 | 3.0 s | 3 | 1 | 30 | 168.3 ms | 25.1 ms | 34.6 ms | 34.3 ms | 30.1 ms | 29.9 ms | 202 ms | 114 ms | 111 ms | 948 ms | 699 | 183 + 137 kbit/s | 181 + 132 kbit/s |
| 1 Mbit/s | 720p30 | 14.2 s | 3 | 3 | 21 | 158.8 ms | 33.5 ms | 35.9 ms | 35.9 ms | 31.1 ms | 30.9 ms | 209 ms | 100 ms | 98 ms | 2334 ms | 544 | 188 + 149 kbit/s | 183 + 133 kbit/s |
| 20 Mbit/s | 1080p30 | 20.6 s | 4 | 0 | 29 | 163.3 ms | 3.6 ms | 35.2 ms | 34.8 ms | 32.7 ms | 29.9 ms | 11 ms | 94 ms | 92 ms | 480 ms | 1249 | 184 + 138 kbit/s | 185 + 139 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s — freada em 0.27 s, 1080p30 em 0.65 s, 720p30 em 1.00 s, 900p30 em 3.05 s

1 Mbit/s — freada em 0.22 s, 720p30 em 0.65 s, freada em 6.62 s, freada em 11.87 s, pausada em 12.25 s, 720p30 em 14.25 s

20 Mbit/s — 900p30 em 5.15 s, 1080p30 em 7.17 s, 900p30 em 13.02 s, 1080p30 em 20.60 s

### Fila de 30 ms

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 60 | 34.3 ms | 10.5 ms | 13.7 ms | 13.7 ms | 11.9 ms | 11.9 ms | 16 ms | 14 ms | 12 ms | 65 ms | 0 | 302 + 145 kbit/s | 300 + 145 kbit/s |
| 4 Mbit/s | 900p30 | 15.6 s | 5 | 2 | 29 | 161.8 ms | 27.0 ms | 18.1 ms | 13.9 ms | 12.2 ms | 12.1 ms | 32 ms | 20 ms | 12 ms | 881 ms | 655 | 214 + 115 kbit/s | 293 + 142 kbit/s |
| 1 Mbit/s | 720p30 | 6.4 s | 3 | 2 | 30 | 48.6 ms | 18.5 ms | 19.0 ms | 14.6 ms | 13.0 ms | 12.9 ms | 39 ms | 21 ms | 14 ms | 2248 ms | 159 | 173 + 101 kbit/s | 293 + 140 kbit/s |
| 20 Mbit/s | 1080p60 | 12.7 s | 3 | 0 | 60 | 41.2 ms | 10.7 ms | 17.7 ms | 13.7 ms | 12.0 ms | 11.9 ms | 19 ms | 19 ms | 12 ms | 54 ms | 0 | 208 + 113 kbit/s | 294 + 143 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s — freada em 0.20 s, 1080p30 em 0.42 s, 900p30 em 3.10 s, 1080p30 em 13.15 s, freada em 13.32 s, 720p30 em 13.52 s, 900p30 em 15.65 s

1 Mbit/s — freada em 0.20 s, 720p30 em 0.42 s, freada em 4.20 s, pausada em 4.42 s, 720p30 em 6.42 s

20 Mbit/s — 900p30 em 8.62 s, 1080p30 em 10.65 s, 1080p60 em 12.67 s

### Cada sentido com a sua vazão

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 60 | 34.4 ms | 10.8 ms | 13.7 ms | 13.7 ms | 11.9 ms | 11.9 ms | 23 ms | 14 ms | 12 ms | 423 ms | 0 | 302 + 145 kbit/s | 299 + 144 kbit/s |
| 4 Mbit/s | 900p30 | 18.8 s | 5 | 2 | 29 | 74.5 ms | 37.2 ms | 18.2 ms | 13.9 ms | 12.1 ms | 12.2 ms | 201 ms | 20 ms | 13 ms | 608 ms | 164 | 176 + 103 kbit/s | 293 + 142 kbit/s |
| 1 Mbit/s | 720p30 | 19.1 s | 7 | 4 | 3 | 115.8 ms | 8.8 ms | 15.2 ms | 14.6 ms | 13.0 ms | 12.9 ms | 206 ms | 21 ms | 14 ms | 8346 ms | 77 | 235 + 122 kbit/s | 294 + 140 kbit/s |
| 20 Mbit/s | 1080p60 | 13.3 s | 3 | 0 | 60 | 40.3 ms | 10.0 ms | 17.5 ms | 13.7 ms | 12.0 ms | 11.9 ms | 20 ms | 19 ms | 13 ms | 46 ms | 0 | 223 + 118 kbit/s | 294 + 142 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s — freada em 0.25 s, 1080p30 em 0.62 s, 900p30 em 1.17 s, 1080p30 em 15.12 s, freada em 16.55 s, 720p30 em 16.72 s, 900p30 em 18.85 s

1 Mbit/s — freada em 0.20 s, 720p30 em 0.52 s, freada em 0.80 s, pausada em 1.02 s, 720p30 em 3.02 s, freada em 4.37 s, pausada em 4.62 s, 720p30 em 8.62 s, freada em 10.65 s, pausada em 11.12 s, 720p30 em 19.12 s

20 Mbit/s — 900p30 em 4.55 s, 1080p30 em 8.57 s, 1080p60 em 13.30 s

### Os dois sentidos dividem a vazão

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 60 | 26.2 ms | 11.1 ms | 13.5 ms | 3.9 ms | 14.5 ms | 3.9 ms | 18 ms | 20 ms | 18 ms | 59 ms | 0 | 747 + 449 kbit/s | 657 + 255 kbit/s |
| 4 Mbit/s | 900p30 | 3.1 s | 3 | 2 | 30 | 41.7 ms | 15.9 ms | 22.3 ms | 4.1 ms | 18.3 ms | 4.1 ms | 201 ms | 208 ms | 206 ms | 510 ms | 113 | 168 + 103 kbit/s | 657 + 255 kbit/s |
| 1 Mbit/s | pausada | 16.4 s | 8 | 5 | 1 | 97.5 ms | 4.0 ms | 11.8 ms | 10.6 ms | 7.1 ms | 5.0 ms | 207 ms | 214 ms | 199 ms | 8241 ms | 13 | 153 + 89 kbit/s | 158 + 85 kbit/s |
| 20 Mbit/s | 1080p60 | 18.5 s | 4 | 0 | 60 | 33.3 ms | 10.8 ms | 17.5 ms | 3.9 ms | 14.3 ms | 4.0 ms | 14 ms | 24 ms | 18 ms | 5466 ms | 0 | 335 + 157 kbit/s | 623 + 243 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s — freada em 0.15 s, 1080p30 em 0.52 s, freada em 0.67 s, 720p30 em 1.02 s, 900p30 em 3.15 s

1 Mbit/s — freada em 0.17 s, 720p30 em 0.92 s, freada em 1.10 s, pausada em 1.32 s, 720p30 em 3.32 s, freada em 3.45 s, pausada em 3.62 s, 720p30 em 7.62 s, freada em 7.77 s, pausada em 8.02 s, 720p30 em 16.02 s, freada em 16.15 s, pausada em 16.42 s

20 Mbit/s — 720p30 em 1.62 s, 900p30 em 3.65 s, 1080p30 em 5.67 s, 1080p60 em 18.47 s
