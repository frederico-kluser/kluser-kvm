# Identidade de cada instalação

**Decisão.** Cada instalação tem um par de chaves Ed25519. A chave pública crua, de 32 bytes, **é** a
identidade: não há conta, certificado, nome ou número que valha por ela.

## Chave privada

A janela mantém a identidade local por pasta de dados. O programa abre a
subpasta privada `instalacao` e reserva a pasta para uma única janela. Na primeira
execução, grava os 32 bytes da semente e os 32 da chave pública em `identidade.key`
com criação exclusiva. Relê e verifica a correspondência antes de usar a identidade.
No Linux e no macOS a pasta usa modo 0700 e o arquivo 0600, ambos da conta atual.
No Windows a DPAPI protege o conteúdo no escopo da conta.

No Unix a proteção do arquivo depende do controle de acesso do sistema e da
proteção do volume. Outro programa rodando como o usuário pode copiar a
identidade e se passar pelo computador autorizado. Proteja backups e, se perder
o dispositivo, revogue o acesso no computador que compartilhava a tela.

A janela não consulta o cofre do sistema. Os pares e configurações de versões
anteriores continuam intactos na pasta original. Como a identidade mudou, é
preciso parear novamente e conceder de novo os acessos desejados. Uma chave
danificada, ou ausente com pares salvos, exige recuperar os dados da instalação.
O aplicativo não recria a identidade nesses casos.

O código curto da janela representa o endereço local. A confirmação das duas
pessoas continua vinculada às identidades completas. Autorizar ver a tela pela
LAN e autorizar o controle são decisões separadas.

Uma chave não exportável, presa ao hardware, seria preferível e ficou de fora. Secure Enclave e TPM não
oferecem Ed25519 de modo uniforme nos três sistemas, e adotar P-256 só em alguns deles criaria dois
perfis de assinatura, com o dobro de caminhos a verificar.

## Assinatura

Um único perfil, `COSE_Sign1` (RFC 9052):

- algoritmo `Ed25519`, identificador −19 (RFC 9864). O −8, `EdDSA`, está obsoleto e é recusado;
- cabeçalho protegido com exatamente dois campos: algoritmo e chave pública de quem assina;
- cabeçalho não protegido vazio e conteúdo sempre presente;
- o fim da assinatura entra como dado externo (`external_aad`), com o papel de quem assina. Uma
  assinatura feita para um fim não vale para outro;
- conteúdo em CBOR determinístico: mapa com chaves inteiras crescentes e inteiros na forma mais curta.

Quem recebe remonta a mensagem e exige os **mesmos bytes**. Assim, campo extra, extensão, codificação
alternativa e sobra são recusados pela mesma regra, sem uma lista de casos a manter.

A verificação usa a forma estrita do Ed25519 e recusa chaves de ordem pequena, com as quais uma
assinatura poderia valer para mensagens diferentes.

## No transporte

A mesma chave identifica a instalação no TLS da rede local, como chave pública crua (RFC 7250), sem
certificado X.509. A chave privada sai de `crates/identity` só por `tls_private_key`, para a biblioteca
de TLS provar a posse dela, em memória que é apagada depois do uso.

## Verificação

- `crates/identity/tests`: reinício, rotação, cofre danificado, cofre que não grava, vetor da RFC 8032,
  troca de cada bit de um envelope, formas alternativas de CBOR.
- `fixtures/signaling`: vetores de uma segunda implementação, conferidos byte a byte nos três sistemas.
- `cargo run -p kkvm-identity --features os-vault --example cofre`: ensaio do cofre real, com uma
  entrada própria que é apagada no fim. Não roda com os testes, porque pode pedir a senha do cofre.
