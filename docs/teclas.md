# Teclas, botões e layouts

O protocolo transporta a **tecla física**, na numeração USB HID. Quem transforma tecla em caractere é
o layout do computador que recebe. A tabela está em `crates/input-map/src/table.rs`.

## Origem dos códigos

| Sistema | Código | Fonte conferida |
|---|---|---|
| Linux | evdev | tabela `hid-input.c` e `input-event-codes.h` do kernel |
| X11 | evdev + 8 | convenção do `xkeyboard-config` |
| Windows | scan code set 1, com prefixo `E0` | documentação de entrada de teclado da Microsoft |
| macOS | código virtual e teclas auxiliares | `Events.h` e `ev_keymap.h` do SDK |

Os testes comparam a tabela com os cabeçalhos do próprio sistema quando eles estão instalados.

## Layouts

| Situação | Resultado esperado |
|---|---|
| ABNT2 → computador configurado como ABNT2 | mesmos caracteres, inclusive `ç`, `/ ?` e ponto do numérico |
| ANSI → computador configurado como US | mesmos caracteres |
| ABNT2 → computador configurado como US | as teclas físicas chegam, os caracteres são os do layout US |
| ISO → ANSI | a tecla à esquerda do Z não existe no teclado ANSI, mas é aplicada normalmente |

A interface mostra os dois formatos e avisa da divergência antes de armar. Nada é remapeado sem
pedido.

`fixtures/layouts` guarda os pares tecla física → caractere usados para verificar cada layout.

## Particularidades

- **ABNT2.** A tecla `/ ?` é HID `0x87` e o ponto do numérico é `0x85`. O macOS as conhece como teclas
  JIS; no Windows a primeira tem scan code `0x73` e a segunda, `0x7E`.
- **Pause** no Windows não segue o padrão das demais e tem tratamento próprio.
- **Print Screen** com Alt muda de código no Windows. O protocolo continua enviando a mesma tecla.
- **Caps, Num e Scroll Lock** são transmitidos como tecla. O estado da trava é o de quem recebe.
- **Cmd e Ctrl** não são trocados. O remapeamento é opcional e vem desligado.
- **Fn** normalmente não chega ao sistema. Em teclado Apple, F8 pode ser a tecla de reprodução, o que
  o ensaio da tecla de saída revela antes de qualquer captura.
- **Mídia** trafega como página de consumo (`0x0C`), quando o sistema a entrega.

## Botões

Numeração HID: 1 esquerdo, 2 direito, 3 roda, 4 voltar, 5 avançar. No X11 os números 4 a 7 são rolagem
e o meio e o direito aparecem trocados; a conversão cuida disso.

## Repetição

A repetição automática não trafega. Quem controla envia só a descida e a subida. No Linux o próprio
sistema de quem recebe repete a tecla mantida; no macOS e no Windows, onde teclas aplicadas não se
repetem sozinhas, quem recebe reenvia a descida na cadência configurada ali.
