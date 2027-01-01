# Recursos do instalador

O desenho original está em `kluser-kvm.svg`. A janela usa a versão de 128 pixels.
Para gerar os recursos de novo, entre nesta pasta. No Linux, use `librsvg2-bin`
e `icoutils` com um diretório temporário.

```sh
work=$(mktemp -d)
for side in 16 24 32 48 64 128 256 512 1024; do
  rsvg-convert -w "$side" -h "$side" -o "$work/$side.png" kluser-kvm.svg
done
cp "$work/128.png" kluser-kvm.png
(cd "$work" && icotool -c -o kluser-kvm.ico 16.png 24.png 32.png 48.png 64.png 128.png -r 256.png)
cp "$work/kluser-kvm.ico" .
mkdir "$work/kluser-kvm.iconset"
for n in 16 32 128 256 512; do
  cp "$work/$n.png" "$work/kluser-kvm.iconset/icon_${n}x${n}.png"
  cp "$work/$((2*n)).png" "$work/kluser-kvm.iconset/icon_${n}x${n}@2x.png"
done
```

No macOS, com a pasta `kluser-kvm.iconset` resultante, execute
`iconutil -c icns -o kluser-kvm.icns kluser-kvm.iconset`.

O gerador de avisos usa os textos das dependências baixadas pelo Cargo. Algumas bibliotecas
do macOS remetem à raiz do repositório de origem, ausente nos pacotes publicados.
Aqui ficam a [licença MIT original](https://github.com/madsmtm/objc2/blob/4fc083f1c6d6784577e38b0ee8dbd344481e2fd2/LICENSE.txt)
e as [notas do projeto objc2](https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md).
Reveja esses textos e os créditos das fontes ao atualizar as dependências.

A janela incorpora a [fonte Inter](../crates/ui/fonts/README.md). O gerador inclui
a [licença da fonte](../crates/ui/fonts/OFL.txt) no arquivo `AVISOS.txt` do instalador.

O identificador `UpgradeCode` do Windows é estável. O WiX gera o identificador da instalação
e os identificadores dos componentes. A versão vem de `version.txt`.
