# Conectar pela internet

Antes da primeira sessão, pareie as duas instalações na rede local. Quem cuida do sinalizador
precisa registrar as duas chaves públicas e permitir esse par. A pessoa no computador que recebe
continua decidindo a cada pedido. O aplicativo não inicia uma conexão pela internet se a rede
local falhar.

Para o cadastro, abra **Mais opções → Internet** em cada computador e use **Copiar chave pública**.
Envie os 64 dígitos pelo canal combinado com quem administra o serviço. Essa chave
identifica a instalação. A [administração do sinalizador](api-signal.md#rodar)
precisa da chave pública de cada lado. O identificador curto de **Ajustes** serve
só para distinguir os computadores. Ao atualizar da versão que usava o cofre do sistema,
cadastre a nova identidade local. A cópia é local e não faz contato com o servidor.

1. Em cada computador, abra **Internet**, confira o nome do servidor de confiança e digite a
   origem HTTPS, como `https://kvm.example.com`. Só **Entrar no servidor** inicia o contato.
   A busca e o recebimento na rede local param. O servidor fica sabendo quais chaves públicas
   esta instalação aceita. Ele não recebe os nomes locais.
2. Se a borda pedir, use o código atual do autenticador. A tela suporta o formulário
   `/entrar` com o campo `codigo` e o cookie opcional `motivo` de [API](api-signal.md).
   Se os dois computadores usam o mesmo autenticador, espere um novo código para o segundo.
   O campo é mascarado, sem histórico de desfazer. A aplicação não salva o código.
3. Em quem recebe, escolha **Ficar visível por 2 minutos**. A visibilidade dura até esse prazo,
   **Parar de receber**, um convite aceito para avaliação ou a saída. Não se renova sozinha.
4. Em quem controla, escolha **Atualizar pares**. Por padrão a conexão tenta o caminho direto
   e pode usar um relay. Nesse modo os dois lados podem conhecer o endereço de rede do par.
   Marque **Usar só relay** antes de convidar para ocultá-lo do par. A falta do relay impede
   a conexão nessa modalidade. O servidor e o relay ainda veem os endereços de suas conexões.
5. Escolha se quer pedir a imagem e clique em **Controlar**. Quem recebe confere o nome e a
   opção de rota, escolhe as permissões e, se permitir a imagem, seleciona um monitor no sistema.
   Se a rota proposta não servir, recuse e peça outro convite. Teste a tecla de saída antes de
   começar. A janela informa a rota efetiva, direta ou por relay UDP, TCP ou TLS.
6. Para encerrar, use a tecla ensaiada ou **Encerrar**. Um novo controle exige nova entrada
   no servidor, visibilidade, autorização e ensaio. **Sair do servidor** desfaz a presença.

## Prazos e falhas

As instalações conferem as assinaturas e o identificador da sessão antes de usar as descrições
da conexão. O servidor só concede tempo depois que ambas falaram. Cada lado renova a cada 15 s.
A concessão nunca passa de 45 s desde o pedido e a sessão dura no máximo uma hora. O motor
desconta 300 ms para mandar parar antes do vencimento. Se a comunicação com o sinalizador
falhar, a conexão já aberta pode continuar pelo tempo restante. Revogação ou expiração da
entrada encerra a sessão. Só depois de voltar ao modo local se pode enviar outro código.

Se o par não aparece, confira a permissão do par no servidor, a visibilidade e o pareamento
nos dois computadores. Se a conexão cai, leia o motivo da rota na janela e consulte
[as portas de saída](firewall.md). Nunca envie chaves privadas, códigos, cookies ou
descrições de conexão no pedido de ajuda.

## Alcance da verificação

O ensaio do [motor](../crates/engine/tests/motor/internet.rs) usa duas mesas simuladas,
um sinalizador real em loopback, uma réplica da borda e um servidor TURN de teste. Abrange
aceite, recusa, código, cancelamento, imagem, entrada, queda do relay e perda do sinalizador.
O [ensaio das duas telas](../crates/ui/tests/telas/internet.rs) iniciou a sessão
direta onze vezes, com um servidor em loopback configurado pela bancada. Depois da
entrada, acionou os controles pelos nomes, confirmou o aviso de endereço, a escolha
da imagem, a tecla de saída e a exigência de novo acesso ao final. A validação de
HTTPS do formulário tem um teste separado. Também conferimos o percurso de
**Copiar chave pública** até a saída por F8 em [dois painéis instalados do
DEB](../reports/instalacao-final.md#controle-com-o-deb-e-o-sinalizador).
A borda privada usou um certificado descartável e códigos simulados.
Repetimos o teste com **Usar só relay**, bloqueando a troca direta de UDP.
Os dois painéis identificaram o relay UDP e a sessão incluiu imagem e
entrada. Nenhum servidor público foi usado.

Na execução de 27 de dezembro de 2026 o controle parou nos dois lados em 44,733 s após
interromper o servidor logo depois da primeira renovação periódica. É uma observação
em uma máquina, sem valor de garantia em hardware diferente.

```sh
cargo test --locked -p kkvm-engine --test motor internet:: -- --include-ignored --skip recuperacao
cargo test --locked -p kkvm-online -p kkvm-signal
cargo test --locked -p kkvm-ui --test telas
```

O [laboratório de NAT](../reports/wan-sim.md) também usa o coturn, com redes isoladas.
Faltam medições com duas operadoras independentes e um provedor de relay contratado.
