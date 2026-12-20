# Ambiente e configuração

## Variáveis do Gateway

| Variável | Obrigatória | Uso |
|---|---|---|
| CHAVE_TOKEN | Não | Legado de migração; o segredo JWT passa a ser persistido em `configuracao_sistema` no MongoDB |
| MONGODB_URI | Sim | URI TLS do cluster MongoDB Atlas |
| MONGODB_BANCO | Não | Banco utilizado pelo núcleo; padrão alpha_core |
| VERSOES_APLICATIVOS | Não | Legado de migração; versões passam a ser lidas de `configuracao_sistema` no MongoDB |
| CHAVES_PUBLICAS_APLICATIVOS | Não | Legado de migração; chaves públicas passam a ser mantidas no cofre MongoDB |
| BIND_ADDR | Não | Endereço de escuta, padrão 0.0.0.0:10000 |
| LOG_LEVEL | Não | Nível dos registros, padrão info |
| EMISSOR_TOKEN | Não | Emissor esperado nos JWT |
| AUDIENCIA_TOKEN | Não | Audiência esperada nos JWT |
| ORIGENS_PERMITIDAS | Não | Lista JSON de origens CORS; padrão [] |
| CONFIAR_IP_ENCAMINHADO | Não | Usa CF-Connecting-IP quando a aplicação está atrás da borda confiável do Render |
| LIMITE_REQUISICOES_IP | Não | Limite por IP e janela; padrão 120 |
| LIMITE_REQUISICOES_CONTA | Não | Limite por conta e janela; padrão 60 |
| JANELA_LIMITE_SEGUNDOS | Não | Duração da janela; padrão 60 |
| TAMANHO_MAXIMO_CORPO_BYTES | Não | Limite de corpo; padrão 65536 e máximo 1048576 |
| TOLERANCIA_ASSINATURA_SEGUNDOS | Não | Janela de validade da assinatura; padrão 300 |
| ACEITAR_ASSINATURA_LEGADA | Não | Padrão true durante migração; false bloqueia clientes sem versão de assinatura 1 |
| IDENTIFICADOR_CHAVE_SERVIDOR | Não | Identificador público da chave do servidor; padrão alpha-core-01 |
| CHAVE_PRIVADA_SERVIDOR | Não | Não utilizada; a semente privada Ed25519 do servidor permanece desativada para não ser persistida em texto claro |
| APLICATIVO_ADMINISTRATIVO | Não | Identificador do aplicativo fundador; padrão alpha-admin |
| SUJEITOS_FUNDADORES | Não | Legado de migração; fundadores e permissões são mantidos em `identidades_fundadores` no MongoDB |
| INTERVALO_TELEMETRIA_SEGUNDOS | Não | Intervalo de agregação em lote; padrão 60, mínimo 10 |
| RETENCAO_TELEMETRIA_DIAS | Não | Retenção TTL dos resumos; padrão 90, máximo 3650 |

## Desenvolvimento local

1. Instale Rust 1.88 ou superior e Cargo.
2. Clone o repositório.
3. Copie .env.example para .env.
4. Gere um segredo aleatório para CHAVE_TOKEN.
5. Cadastre pelo menos uma versão permitida e uma chave pública válida para cada aplicativo habilitado.
6. Cadastre o aplicativo alpha-admin e sua chave pública.
7. Configure SUJEITOS_FUNDADORES como uma lista JSON com os valores exatos do claim sub dos fundadores. Deixe [] para manter o acesso administrativo fechado.
8. Inclua telemetria:ler e identidade:gerenciar nos tokens administrativos conforme a operacao; use telemetria:enviar nos aplicativos que enviarao heartbeat.
9. Gere uma chave Ed25519 exclusiva do servidor, configure CHAVE_PRIVADA_SERVIDOR no Render e obtenha a chave publica pelo endpoint /api/v1/identidades/chave-servidor.
9. Execute os comandos de qualidade documentados no README.

Os valores de .env.example são ilustrativos. O serviço não inicia enquanto as configurações obrigatórias não forem substituídas por valores válidos.

## Segredos

- Nunca faça commit de .env, tokens, senhas, certificados privados ou URI com credenciais.
- Use variáveis protegidas do Render para segredos de produção.
- Use credenciais de menor privilégio para cada ambiente.
- Não exponha CHAVE_TOKEN ou MONGODB_URI ao frontend, website de testes ou aplicativo Android.
- Não registre tokens, assinaturas completas, chaves privadas ou dados sensíveis em logs.

## Chaves de assinatura

Cada instalação de aplicativo deve possuir um par Ed25519 próprio. A chave privada fica no dispositivo e nunca é enviada ao servidor. O Alpha Core recebe somente a chave pública em Base64, associada ao identificador da instalação.

Para gerar uma chave de teste fora do repositório com OpenSSL:

    openssl genpkey -algorithm ED25519 -out chave-privada.pem
    openssl pkey -in chave-privada.pem -pubout -outform DER | tail -c 32 | base64 -w 0

A chave privada não deve ser enviada ao GitHub nem configurada no Render. O segundo comando imprime somente a chave pública codificada.

## Cofre de Identidade

O MongoDB mantem chaves publicas por aplicativo e instalacao, identificadores JWT revogados e hashes de nonces utilizados. A revogacao de chave e imediata para novas requisicoes. A importacao inicial por CHAVES_PUBLICAS_APLICATIVOS nao reativa registros revogados. A rotacao deve cadastrar a chave nova, validar uma requisicao com ela e somente depois revogar a antiga.

A assinatura das respostas protegidas exige CHAVE_PRIVADA_SERVIDOR. O endpoint publico fornece a chave publica correspondente. Tokens que precisem de revogacao individual devem incluir um claim jti unico de 16 a 128 caracteres.

## MongoDB Atlas

O barramento, o Delta Sync e a telemetria utilizam MongoDB Atlas para persistir eventos, inscrições, deltas, resumos agregados e heartbeats. Configure MONGODB_URI com a URI TLS do cluster e MONGODB_BANCO com o nome do banco. Use usuário dedicado com permissões mínimas sobre esse banco e libere somente o acesso de rede necessário ao Render. A URI real deve existir somente no ambiente de execução.

## Assinatura Ed25519 do servidor

Gere o par em ambiente seguro:

    openssl genpkey -algorithm ED25519 -out servidor-privada.pem
    openssl pkey -in servidor-privada.pem -pubout -outform DER | tail -c 32 | base64 -w 0
    openssl pkey -in servidor-privada.pem -outform DER | tail -c 32 | base64 -w 0

O segundo comando retorna a chave publica; o terceiro retorna a semente privada em Base64. Configure somente a semente privada como segredo no Render. Nunca a compartilhe com clientes ou versione o arquivo PEM.

## Render

O render.yaml e o Dockerfile preparam o serviço HTTP para implantação. Antes de implantar, configure CHAVE_TOKEN, MONGODB_URI, VERSOES_APLICATIVOS e CHAVES_PUBLICAS_APLICATIVOS no ambiente do serviço.

O serviço usa a rota /saude para health check. O cabeçalho CF-Connecting-IP só é considerado quando CONFIAR_IP_ENCAMINHADO estiver habilitado e o tráfego chegar pela borda confiável da hospedagem. Não use X-Forwarded-For como fonte única de IP para decisões de segurança.
