# Preparar uma única rota para o sinalizador

O sinalizador só atende em loopback. O nome `kvm.example.com` é fictício. A operação
pública depende do responsável pela zona, da borda HTTPS com TOTP e de uma janela em
que seja possível desfazer a mudança. O aplicativo local funciona sem esse serviço.

## Ensaie a volta antes de começar

Na raiz do projeto, execute em uma VM ou em um runner descartável com Python 3 e Rust.

```sh
cargo test --locked -p kkvm-signal --test preflight
cargo test --locked -p kkvm-signal --test programa
cargo test --locked -p kkvm-engine --test motor internet:: -- --include-ignored --skip recuperacao
```

O [piloto](preflight/test_piloto.py) usa um diretório temporário, porta aleatória em
`127.0.0.1`, STUN desativado e nenhum provedor TURN. A rota e a decisão da borda ficam
na memória do teste. O programa pede um desafio à API, remove a rota, confere o
inventário completo e só então encerra o sinalizador. O [relatório](../reports/piloto-online.md)
delimita o que ainda precisa ser repetido no ambiente escolhido.

## Antes de qualquer mudança externa

1. Combine quem responde pelo DNS, pelo túnel, pela borda e pela reversão. Separe o
   nome exato, a porta, a máquina, a nota de identificação e a política de persistência.
   Use os arquivos privados descritos no [roteiro de domínio](roteiro-dominio.md).
2. Compile com `cargo build --release --locked -p kkvm-signal`. Use uma conta sem
   privilégios e um diretório privado para o registro. Restrinja o acesso aos arquivos
   dessa conta. Guarde uma cópia protegida do registro antes de modificá-lo.
3. Cadastre as duas fichas públicas e permita apenas o par de teste. Os comandos estão
   no [contrato da API](../docs/api-signal.md). O servidor não substitui o pareamento
   entre os computadores. Comece sem credenciais TURN. Antes de habilitá-las, confira
   os limites e a chave de corte em [custos](../docs/custos.md).
4. Inicie `kluser-kvm-signal servir --origem https://kvm.example.com --porta 19445 --stun nenhum`
   com a origem substituída pela autorizada. Confira o endereço de escuta e o dono da
   porta. Para o piloto com NAT use apenas os serviços STUN e TURN combinados.
5. Configure a borda para exigir o código e para excluir corpos, cabeçalhos de
   autorização, cookies e parâmetros de consulta dos registros. Desative o cache do
   sinalizador. Confira o caminho de entrada que o [aplicativo usa](../docs/suporte-online.md).
   Pare se a borda expuser a API diretamente.

## Abrir e verificar

Execute o [roteiro](roteiro-dominio.md#publicar) com inventários completos em memória.
Exija aprovação antes de criar a rota e depois de criá-la. Conserve o primeiro inventário
em memória até terminar a validação. A rota precisa estar ativa, com a configuração
combinada, e todos os demais serviços devem ficar intactos. Nunca imprima os inventários.

Em duas redes independentes, confirme que uma visita sem a sessão da borda pede o código.
Com o aplicativo, teste aceite, recusa, revogação, perda do sinalizador e saída local.
Confira a rota nos dois lados, com e sem imagem. No modo só relay, confira também os
contadores do firewall. Anote apenas resultados, contagens e percentis na
[matriz WAN](../reports/wan-matrix.csv).

## Desfazer

Diante de acesso inesperado, diferença no inventário, perda da proteção da borda ou falha
do piloto, interrompa novas sessões e siga [desfazer](roteiro-dominio.md#desfazer).
Confira a autoria antes da remoção, mesmo quando a rota estiver inativa. Se a autoria
divergir, pare e envolva o operador do domínio. Nunca apague uma rota pela porta ou pelo
nome isolado. Retire apenas a rota criada, confira o estado anterior e a ausência do
nome no roteador. Pare o serviço, retire seu início automático, revogue as credenciais
do piloto e confirme o funcionamento local sem internet.
