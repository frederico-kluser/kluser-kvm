# Instalar uma compilação de teste

Os pacotes deste roteiro são locais. A aprovação de uma versão pública depende
da [decisão de entrega](../reports/decisao-final.md). Para gerar um pacote do
próprio sistema, siga [Como compilar](build.md).

## Antes de instalar

1. Escolha uma VM limpa ou um runner descartável. A instalação de ensaio usa os
   diretórios normais de aplicativos e exige privilégios de instalação.
2. Em `dist`, localize `kluser-kvm-<versão>-<alvo>` com a extensão do sistema.
   O arquivo `.sha256` ao lado registra o resumo do instalador. Para detectar
   troca ou corrupção, confira o resumo contra uma cópia confiável da medição.
   Um resumo que veio junto com um pacote desconhecido não comprova a origem.
3. Confira a [compatibilidade](compatibilidade.md) e as [permissões](permissoes.md).
   A instalação não concede controle remoto, autoriza captura nem pareia máquinas.

## Windows x64

No PowerShell, substitua o nome entre aspas pelo MSI que acabou de gerar.
Compare o valor retornado com o primeiro campo de `<arquivo>.sha256`.

```powershell
$pacote = (Resolve-Path ".\dist\<arquivo>.msi").Path
Get-FileHash -Algorithm SHA256 -LiteralPath $pacote
Get-Content -LiteralPath "$pacote.sha256"
```

Abra o MSI e acompanhe o Windows Installer. O atalho **Kluser KVM** aparece
no menu Iniciar. O auxiliar `kluser-kvm-captura.exe` foi feito para uma única escolha
de fonte por processo e fica ao lado da janela e do agente. A instalação de teste não tem assinatura pública de editor.
Aplique a política normal do sistema. Se houver bloqueio, faça o ensaio em
um ambiente que aceite o pacote local.

```powershell
$programa = Join-Path $env:ProgramFiles "Kluser KVM\kluser-kvm.exe"
& $programa --version
& $programa diagnostico
```

Para remover, feche o programa e desinstale **Kluser KVM** em Aplicativos
instalados. O MSI também aceita a opção de remoção ao ser aberto novamente.

## macOS em Apple Silicon

```sh
(cd dist && shasum -a 256 -c '<arquivo>.pkg.sha256')
```

Abra o PKG local. O destino é `/Applications/Kluser KVM.app`. A assinatura
ad hoc serve à verificação local do bundle. O pacote ainda depende de assinatura
de distribuição e notarização para uma entrega pública.

Para compilações locais sucessivas, quem gera o pacote pode definir
`KKVM_MAC_SIGN_IDENTITY` com uma identidade de assinatura de código válida
para o aplicativo. O instalador usa a mesma identidade no agente e na janela.
Sem essa variável, a assinatura ad hoc muda quando o binário muda e o macOS
pode exigir [nova autorização](permissoes.md#macos). O uso de assinatura estável
em atualizações ainda precisa de validação.

```sh
app='/Applications/Kluser KVM.app'
codesign --verify --deep --strict "$app"
"$app/Contents/MacOS/kluser-kvm" --version
"$app/Contents/MacOS/kluser-kvm" diagnostico
```

Para remover a instalação de teste, encerre o programa, mova essa cópia do
aplicativo para a Lixeira e, se precisar remover o recibo do instalador, use
`sudo pkgutil --forget app.kluser.kvm`. O recibo sozinho não remove o aplicativo.

## Ubuntu 26.04

```sh
(cd dist && sha256sum -c '<arquivo>.deb.sha256')
sudo apt install './dist/<arquivo>.deb'
kluser-kvm --version
kluser-kvm diagnostico
```

O atalho fica no menu de aplicativos. Os três executáveis ficam juntos em
`/opt/kluser-kvm`, com um link em `/usr/bin`. Para remover o pacote de teste após
fechar a janela, execute `sudo apt purge kluser-kvm`.

## Conferência comum

A versão exibida deve corresponder ao arquivo `version.txt` da revisão que gerou
o pacote. O diagnóstico precisa responder sobre a sessão gráfica, a entrada e
a imagem. Sem sessão gráfica, espere limitações na entrada e na escolha da fonte.
Não mova só o executável da janela. Ele precisa encontrar os auxiliares instalados.

Confira `AVISOS.txt`, `RUST.html`, `LICENSE` e `LICENSE-MIT` junto dos programas,
ou em `Contents/Resources` no macOS. Os [recursos do pacote](../packaging/README.md)
explicam a origem do ícone e dos textos. O verificador procura também os créditos
das quatro fontes embutidas.

A remoção dos programas é separada da revogação de pares, das permissões do
sistema e da [identidade local](adr/identidade.md) na pasta de dados. Encerre as sessões e
desfaça os pares desejados antes de remover o aplicativo.

## Ensaio automático

Em uma VM descartável sem instalação anterior, execute `ci/pacote.py --testar`
com o mesmo interpretador do [roteiro de compilação](build.md) e a variável
`KKVM_VM_DESCARTAVEL=1`. O script cria o pacote, instala, confere os programas e
avisos, executa o diagnóstico, abre a janela principal, pede o fechamento
normal e remove a cópia instalada. No Windows usa PowerShell 7 e no macOS
usa o compilador Swift das ferramentas do Xcode. No Linux e no macOS o ensaio
usa `sudo -n`. O CI reconhece o runner hospedado sem a variável de laboratório.

No Linux, comece como usuário comum com a preparação do job `testes`.
A bancada cria duas redes isoladas e executa duas instâncias do DEB em servidores
Xvfb distintos. Na ida, B autoriza a imagem e oferece uma fonte sintética por
um portal de teste. Na volta, as pontas trocam de papel e mantêm a imagem
desligada. Com dois novos perfis, o teste cadastra as duas chaves públicas,
entra por HTTPS e confere outra sessão direta com imagem. O sinalizador roda
na rede isolada, com um formulário que aceita códigos de uso único simulados.
Outra sessão usa o coturn privado e `nftables` para bloquear a rota direta.
O controle opera sobre as janelas de ensaio. Os barramentos, a autoridade
certificadora, os diretórios pessoais e os dados de instalação são temporários. A montagem sem `--testar`
dispensa a criação dessas redes e não requer privilégios de instalação.

Os [resultados de instalação](../reports/instalacao-final.md) separam a verificação
automática de uma instalação assistida por uma pessoa.
