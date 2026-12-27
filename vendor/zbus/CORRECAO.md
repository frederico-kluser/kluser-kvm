# Compatibilidade temporária do zbus 5

O AccessKit e o cofre Secret Service do Linux ainda requerem a série 5.
Esta cópia contém a biblioteca, o manifesto sem alvos auxiliares, o README e a licença MIT de
[zbus 5.19.0](https://crates.io/crates/zbus/5.19.0).
O exemplo de endereço em `src/connection/builder.rs` usa um caminho fictício.
O SHA-256 do pacote original é `5db4be7c075cb421e4b7ee645541604239bd243ba7c357511f4ff3a74b555907`.

A correção de [RUSTSEC-2026-0724](https://github.com/z-galaxy/zbus/pull/2251)
foi adaptada para o leitor da série 5. Em `src/message`, `field_code.rs` distingue o campo reservado
zero das extensões, `fields.rs` consome o valor e ignora a extensão e `header.rs` preserva só os bits
de controle conhecidos. O leitor continua validando o tipo dos campos conhecidos. O adaptador do
projeto usa diretamente a série 6 corrigida.

Verifique com `cargo test -p kkvm-platform-linux --test cabecalho` no Linux. Quando os consumidores
migrarem, retire a dependência de teste `zbus5`, o teste, o patch e esta pasta. Confirme a árvore com
`cargo tree --target x86_64-unknown-linux-gnu -i zbus` e rode `cargo deny check`.
