# Identidade de cada instalação

**Decisão.** Cada instalação tem um par de chaves Ed25519. A chave pública crua, de 32 bytes, **é** a
identidade: não há conta, certificado, nome ou número que valha por ela.

## Chave privada

A semente de 32 bytes fica no cofre do sistema, no escopo do usuário:

| Sistema | Cofre |
|---|---|
| macOS | Keychain do usuário |
| Windows | Gerenciador de Credenciais, protegido por DPAPI, persistência local (não acompanha a conta em outros computadores) |
| Linux | Secret Service: GNOME Keyring, KWallet ou equivalente |

- Falha de cofre é erro, com orientação. A chave **nunca** é gravada em arquivo como alternativa.
- Conteúdo danificado também é erro. Trocá-lo em silêncio desfaria os pareamentos sem aviso.
- Sem cofre, a pessoa pode escolher uma identidade temporária. Ela existe só na memória e exige parear
  de novo a cada execução.
- Trocar a identidade invalida a confiança: os pares conhecem a chave antiga, e a lista local de pares
  pertence à identidade que a criou.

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
