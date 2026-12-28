# Piloto do sinalizador em loopback

Em 27 de dezembro de 2026 o executável do sinalizador participou de um ciclo de abertura
e retirada em macOS arm64. O teste usou uma porta de loopback escolhida pelo sistema, uma
pasta temporária e inventários fictícios. Não houve alteração em serviço, domínio ou DNS.

| Etapa | Observação | Origem |
|---|---|---|
| Antes da rota | 404 | roteador simulado |
| Aprovação da proposta e da rota criada | uma rota adicional ativa | verificador e inventário em memória |
| Borda sem admissão | 403 | decisão simulada |
| Desafio depois da admissão | 200, tipo da API v1, sem cache e com desafio | HTTP do binário local |
| Retirada com o serviço ainda aberto | 404, inventário idêntico ao inicial | roteador simulado e verificador |
| Encerramento | processo finalizado | observação do processo filho |

O verificador também rejeitou nomes repetidos no roteador, processo sem identificador
válido, permissão de dispensar o login, senha na URL e persistência divergente.
Uma rota inativa ou desatualizada impede aprovar a publicação. Ainda é possível
retirá-la quando a autoria e as outras proteções conferem.

O teste integrado da aplicação usa outra bancada, com a borda de ensaio, os dois motores
e o sinalizador. A perda da renovação parou os dois lados dentro dos 45 s na execução
descrita em [suporte online](../docs/suporte-online.md). A [matriz de transporte](wan-matrix.csv)
separa os ensaios com coturn das redes externas pendentes.

Para reproduzir, siga a [primeira etapa do roteiro de operação](../ops/deploy-signal.md).
Continuam pendentes a implantação autorizada, o HTTPS e o TOTP da borda de produção,
a persistência após reinício, a retirada no gerenciador real e o ensaio com duas
operadoras e um serviço de relay contratado.
