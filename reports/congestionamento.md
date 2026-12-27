# Entrada durante o congestionamento

Em 27 de dezembro de 2026 os sete testes de `congestionamento.rs` passaram. Seis cobrem sete cenas
e 26 fases com vídeo, cada uma repetida sem vídeo. O teste usa o transporte WebRTC, a política de
qualidade, a numeração da entrada e os pulsos do produto. A rede, a imagem, o codec, as teclas, o
mouse de 1.000 Hz e o relógio são simulados. Não houve captura física.

- Nenhuma sessão perdeu a confirmação de entrada. Cada fase teve no máximo oito mudanças de
  qualidade e cinco freadas. Os limites do teste são nove e seis, respectivamente.
- Nos oito segundos finais de cada fase, o maior acréscimo observado no p95 foi de 21,1 ms no
  movimento e 17,5 ms nas teclas, contra o limite de 30 ms. Ambos ocorreram a 4 Mbit/s com
  os dois sentidos compartilhando a banda.
- Na volta a 20 Mbit/s, todas as cenas terminaram em 1080p60. A 1 Mbit/s houve pausas e
  congelamentos de vários segundos. A coluna de qualidade informa o estado final. A cadência
  e o maior congelamento mostram quanto da imagem chegou durante o caminho.
- As colunas de idade, fila, movimento e teclas mostram o p95 da parte estável. Os piores
  tempos incluem as transições. As colunas de dados medem os dois sentidos da via de dados.

O sétimo teste mantém a banda em 20 Mbit/s. Atrasar a imagem em 300 ms reduziu a qualidade
de 1080p60 para 720p30. Aos 800 ms o envio pausou. Ao normalizar o atraso, voltaram os quadros
e a qualidade máxima em até 20 segundos. Em outro teste, com soquetes de verdade em loopback,
o motor confirmou a retomada dos quadros e dos cliques. Nesse caso a banda estimada varia com a
carga da máquina.

## Reprodução

Use um arquivo novo, pois cada cena acrescenta uma tabela. Execute a partir da raiz.

```sh
resultado=$(mktemp)
KKVM_RELATORIO="$resultado" cargo test --locked -p kkvm-transport --test congestionamento -- --test-threads=1
cat "$resultado"
```

## Medidas em tempo virtual

### Começo a 2 Mbit/s

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 2 Mbit/s | 720p30 | 1.0 s | 2 | 2 | 30 | 86.0 ms | 44.2 ms | 18.3 ms | 14.1 ms | 12.4 ms | 12.4 ms | 205 ms | 75 ms | 69 ms | 1027 ms | 231 | 187 + 107 kbit/s | 300 + 144 kbit/s |
| 20 Mbit/s | 1080p60 | 7.0 s | 3 | 0 | 60 | 41.9 ms | 10.5 ms | 17.5 ms | 13.7 ms | 11.9 ms | 12.0 ms | 25 ms | 19 ms | 12 ms | 55 ms | 0 | 198 + 110 kbit/s | 294 + 142 kbit/s |

2 Mbit/s: freada em 0.20 s, 900p30 em 0.52 s, freada em 0.77 s, 720p30 em 1.02 s

20 Mbit/s: 900p30 em 2.92 s, 1080p30 em 4.95 s, 1080p60 em 6.97 s

### Tela parada

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 4 | 22.1 ms | 0.0 ms | 13.7 ms | 13.7 ms | 12.0 ms | 12.0 ms | 16 ms | 14 ms | 12 ms | 252 ms | 0 | 300 + 145 kbit/s | 300 + 145 kbit/s |
| 4 Mbit/s | 1080p30 | 0.6 s | 1 | 1 | 4 | 31.0 ms | 0.7 ms | 13.9 ms | 13.9 ms | 12.1 ms | 12.1 ms | 99 ms | 14 ms | 12 ms | 369 ms | 0 | 295 + 142 kbit/s | 293 + 142 kbit/s |
| 1 Mbit/s | 720p30 | 0.9 s | 1 | 1 | 4 | 41.5 ms | 10.1 ms | 15.5 ms | 14.6 ms | 12.9 ms | 12.9 ms | 135 ms | 19 ms | 13 ms | 428 ms | 0 | 278 + 136 kbit/s | 288 + 138 kbit/s |
| 20 Mbit/s | 1080p60 | 7.3 s | 3 | 0 | 4 | 22.1 ms | 0.0 ms | 13.7 ms | 13.7 ms | 11.9 ms | 12.0 ms | 9 ms | 15 ms | 12 ms | 253 ms | 0 | 293 + 142 kbit/s | 294 + 142 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s: freada em 0.25 s, 1080p30 em 0.57 s

1 Mbit/s: freada em 0.77 s, 720p30 em 0.92 s

20 Mbit/s: 900p30 em 3.17 s, 1080p30 em 5.25 s, 1080p60 em 7.27 s

### Com 1% de perda

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 57 | 119.2 ms | 10.7 ms | 34.3 ms | 33.8 ms | 29.7 ms | 29.4 ms | 27 ms | 43 ms | 31 ms | 331 ms | 415 | 196 + 129 kbit/s | 202 + 131 kbit/s |
| 4 Mbit/s | 900p30 | 1.2 s | 2 | 1 | 30 | 132.9 ms | 34.7 ms | 34.9 ms | 34.2 ms | 29.8 ms | 30.0 ms | 201 ms | 48 ms | 39 ms | 915 ms | 290 | 177 + 116 kbit/s | 175 + 114 kbit/s |
| 1 Mbit/s | pausada | 12.9 s | 5 | 3 | 3 | 108.1 ms | 11.5 ms | 35.2 ms | 35.2 ms | 30.3 ms | 30.3 ms | 203 ms | 46 ms | 40 ms | 4347 ms | 154 | 175 + 116 kbit/s | 172 + 114 kbit/s |
| 20 Mbit/s | 1080p60 | 22.4 s | 4 | 0 | 58 | 132.0 ms | 10.6 ms | 34.3 ms | 34.3 ms | 29.7 ms | 29.7 ms | 27 ms | 93 ms | 88 ms | 8131 ms | 604 | 178 + 119 kbit/s | 175 + 117 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s: freada em 0.22 s, 1080p30 em 0.65 s, 900p30 em 1.20 s

1 Mbit/s: freada em 0.37 s, pausada em 0.75 s, 720p30 em 2.75 s, freada em 7.72 s, pausada em 8.15 s, 720p30 em 12.15 s, freada em 12.85 s, pausada em 12.95 s

20 Mbit/s: 720p30 em 0.95 s, 900p30 em 13.32 s, 1080p30 em 19.12 s, 1080p60 em 22.42 s

### Com 3% de perda

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 58 | 128.4 ms | 5.9 ms | 34.7 ms | 34.3 ms | 29.8 ms | 29.9 ms | 27 ms | 48 ms | 40 ms | 336 ms | 1046 | 196 + 148 kbit/s | 209 + 164 kbit/s |
| 4 Mbit/s | 900p30 | 3.0 s | 3 | 1 | 30 | 172.5 ms | 26.7 ms | 34.8 ms | 34.3 ms | 30.1 ms | 29.9 ms | 202 ms | 114 ms | 111 ms | 948 ms | 703 | 184 + 138 kbit/s | 181 + 132 kbit/s |
| 1 Mbit/s | 720p30 | 16.1 s | 5 | 4 | 21 | 274.7 ms | 73.7 ms | 35.9 ms | 35.9 ms | 30.9 ms | 30.9 ms | 206 ms | 78 ms | 76 ms | 2248 ms | 486 | 186 + 143 kbit/s | 183 + 133 kbit/s |
| 20 Mbit/s | 1080p60 | 33.6 s | 5 | 0 | 50 | 141.5 ms | 7.0 ms | 34.6 ms | 34.8 ms | 29.8 ms | 29.9 ms | 26 ms | 100 ms | 100 ms | 666 ms | 1634 | 189 + 147 kbit/s | 185 + 139 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s: freada em 0.27 s, 1080p30 em 0.65 s, 720p30 em 1.00 s, 900p30 em 3.05 s

1 Mbit/s: freada em 0.20 s, 720p30 em 0.65 s, freada em 0.92 s, pausada em 1.25 s, 720p30 em 3.25 s, freada em 9.20 s, freada em 13.85 s, pausada em 14.15 s, 720p30 em 16.15 s

20 Mbit/s: 900p30 em 7.32 s, 1080p30 em 9.35 s, 1080p60 em 21.52 s, 1080p30 em 31.57 s, 1080p60 em 33.60 s

### Fila de 30 ms

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 60 | 34.3 ms | 10.5 ms | 13.7 ms | 13.7 ms | 11.9 ms | 11.9 ms | 16 ms | 14 ms | 12 ms | 65 ms | 0 | 302 + 145 kbit/s | 300 + 145 kbit/s |
| 4 Mbit/s | 1080p30 | 19.8 s | 7 | 3 | 29 | 90.9 ms | 20.5 ms | 18.0 ms | 13.9 ms | 12.1 ms | 12.1 ms | 32 ms | 19 ms | 12 ms | 881 ms | 574 | 234 + 122 kbit/s | 293 + 142 kbit/s |
| 1 Mbit/s | pausada | 13.0 s | 6 | 4 | 1 | 162.3 ms | 2.6 ms | 14.9 ms | 14.6 ms | 12.9 ms | 12.9 ms | 39 ms | 21 ms | 14 ms | 4126 ms | 272 | 233 + 121 kbit/s | 293 + 140 kbit/s |
| 20 Mbit/s | 1080p60 | 17.2 s | 4 | 0 | 60 | 49.5 ms | 10.8 ms | 13.7 ms | 13.7 ms | 11.9 ms | 11.9 ms | 15 ms | 15 ms | 12 ms | 8080 ms | 0 | 296 + 143 kbit/s | 294 + 143 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s: freada em 0.20 s, 1080p30 em 0.42 s, 900p30 em 3.10 s, freada em 9.35 s, 720p30 em 9.40 s, 900p30 em 11.52 s, freada em 13.40 s, 720p30 em 13.62 s, 900p30 em 17.75 s, 1080p30 em 19.77 s

1 Mbit/s: freada em 0.30 s, 720p30 em 0.52 s, freada em 5.45 s, pausada em 5.62 s, 720p30 em 7.62 s, freada em 8.65 s, pausada em 8.72 s, 720p30 em 12.72 s, freada em 13.02 s, pausada em 13.05 s

20 Mbit/s: 720p30 em 1.05 s, 900p30 em 3.27 s, 1080p30 em 15.12 s, 1080p60 em 17.17 s

### Cada sentido com a sua vazão

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 60 | 34.4 ms | 10.8 ms | 13.7 ms | 13.7 ms | 11.9 ms | 11.9 ms | 23 ms | 14 ms | 12 ms | 423 ms | 0 | 302 + 145 kbit/s | 299 + 144 kbit/s |
| 4 Mbit/s | 900p30 | 18.8 s | 5 | 2 | 29 | 74.5 ms | 37.2 ms | 18.2 ms | 13.9 ms | 12.1 ms | 12.2 ms | 201 ms | 20 ms | 13 ms | 608 ms | 164 | 176 + 103 kbit/s | 293 + 142 kbit/s |
| 1 Mbit/s | 720p30 | 19.6 s | 7 | 4 | 1 | 109.7 ms | 4.3 ms | 15.7 ms | 14.6 ms | 12.9 ms | 12.9 ms | 206 ms | 21 ms | 14 ms | 8228 ms | 26 | 230 + 120 kbit/s | 294 + 140 kbit/s |
| 20 Mbit/s | 1080p60 | 15.7 s | 3 | 0 | 60 | 41.0 ms | 10.5 ms | 17.7 ms | 13.7 ms | 12.0 ms | 11.9 ms | 30 ms | 19 ms | 12 ms | 50 ms | 0 | 215 + 115 kbit/s | 294 + 142 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s: freada em 0.25 s, 1080p30 em 0.62 s, 900p30 em 1.17 s, 1080p30 em 15.12 s, freada em 16.55 s, 720p30 em 16.72 s, 900p30 em 18.85 s

1 Mbit/s: freada em 0.20 s, 720p30 em 0.52 s, freada em 0.80 s, pausada em 1.02 s, 720p30 em 3.02 s, freada em 4.42 s, pausada em 4.72 s, 720p30 em 8.72 s, freada em 11.30 s, pausada em 11.62 s, 720p30 em 19.62 s

20 Mbit/s: 900p30 em 6.05 s, 1080p30 em 13.70 s, 1080p60 em 15.70 s

### Os dois sentidos dividem a vazão

| Vazão | Imagem no fim | Última mudança | Mudanças | Freadas | Quadros/s | Idade da imagem | Fila da rede | Movimento | Movimento sem imagem | Teclas | Teclas sem imagem | Pior fila | Pior movimento | Pior tecla | Imagem congelada | Pacotes perdidos | Dados | Dados sem imagem |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 20 Mbit/s | 1080p60 | — | 0 | 0 | 60 | 26.2 ms | 11.1 ms | 13.5 ms | 3.9 ms | 14.5 ms | 3.9 ms | 18 ms | 20 ms | 18 ms | 59 ms | 0 | 747 + 449 kbit/s | 657 + 255 kbit/s |
| 4 Mbit/s | 900p30 | 3.1 s | 3 | 2 | 30 | 43.9 ms | 18.6 ms | 25.2 ms | 4.1 ms | 21.6 ms | 4.1 ms | 201 ms | 208 ms | 206 ms | 510 ms | 113 | 169 + 106 kbit/s | 657 + 255 kbit/s |
| 1 Mbit/s | pausada | 17.5 s | 8 | 5 | 1 | 104.3 ms | 8.4 ms | 15.7 ms | 10.6 ms | 8.4 ms | 5.0 ms | 207 ms | 215 ms | 198 ms | 8299 ms | 18 | 156 + 91 kbit/s | 158 + 85 kbit/s |
| 20 Mbit/s | 1080p60 | 19.6 s | 4 | 0 | 60 | 33.2 ms | 10.8 ms | 17.7 ms | 3.9 ms | 14.3 ms | 4.0 ms | 14 ms | 24 ms | 17 ms | 5312 ms | 0 | 347 + 160 kbit/s | 623 + 243 kbit/s |

20 Mbit/s sem mudanças.

4 Mbit/s: freada em 0.15 s, 1080p30 em 0.52 s, freada em 0.67 s, 720p30 em 1.02 s, 900p30 em 3.15 s

1 Mbit/s: freada em 0.20 s, 720p30 em 0.77 s, freada em 1.75 s, pausada em 1.92 s, 720p30 em 3.92 s, freada em 4.17 s, pausada em 4.42 s, 720p30 em 8.42 s, freada em 8.70 s, pausada em 9.02 s, 720p30 em 17.02 s, freada em 17.30 s, pausada em 17.52 s

20 Mbit/s: 720p30 em 2.62 s, 900p30 em 4.65 s, 1080p30 em 6.67 s, 1080p60 em 19.57 s
