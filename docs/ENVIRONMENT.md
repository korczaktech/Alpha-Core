# Ambiente e configuração

## Variáveis do Gateway

| Variável | Obrigatória | Uso |
|---|---|---|
| CHAVE_TOKEN | Sim | Segredo de validação dos JWT, mínimo 32 bytes |
| MONGODB_URI | Sim | URI TLS do cluster MongoDB Atlas |
| MONGODB_BANCO | Não | Banco utilizado pelo núcleo; padrão alpha_core |
| VERSOES_APLICATIVOS | Sim | Lista JSON de versões permitidas por aplicativo |
| CHAVES_PUBLICAS_APLICATIVOS | Sim | Chaves públicas Ed25519 por aplicativo e instalação |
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
| APLICATIVO_ADMINISTRATIVO | Não | Identificador do aplicativo fundador; padrão alpha-admin |
| SUJEITOS_FUNDADORES | Não | Lista JSON de sujeitos autorizados; padrão [] (acesso fechado) |
| INTERVALO_TELEMETRIA_SEGUNDOS | Não | Intervalo de agregação em lote; padrão 60, mínimo 10 |
| RETENCAO_TELEMETRIA_DIAS | Não | Retenção TTL dos resumos; padrão 90, máximo 3650 |

## Desenvolvimento local

1. Instale Rust 1.88 ou superior e Cargo.
2. Clone o repositório.
3. Copie .env.example para .env.
4. Gere um segredo aleatório para CHAVE_TOKEN.
5. Cadastre pelo menos uma versão permitida e uma chave pública válida para cada aplicativo habilitado.\n6. Cadastre o aplicativo alpha-admin e sua chave pública.\n7. Configure SUJEITOS_FUNDADORES como uma lista JSON com os valores exatos do claim sub dos fundadores. Deixe [] para manter o acesso administrativo fechado.\n8. Inclua telemetria:ler no token do aplicativo administrativo e telemetria:enviar nos aplicativos que enviarão heartbeat.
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

## MongoDB Atlas

O barramento, o Delta Sync e a telemetria utilizam MongoDB Atlas para persistir eventos, inscrições, deltas, resumos agregados e heartbeats. Configure MONGODB_URI com a URI TLS do cluster e MONGODB_BANCO com o nome do banco. Use usuário dedicado com permissões mínimas sobre esse banco e libere somente o acesso de rede necessário ao Render. A URI real deve existir somente no ambiente de execução.

## Render

O render.yaml e o Dockerfile preparam o serviço HTTP para implantação. Antes de implantar, configure CHAVE_TOKEN, MONGODB_URI, VERSOES_APLICATIVOS e CHAVES_PUBLICAS_APLICATIVOS no ambiente do serviço.

O serviço usa a rota /saude para health check. O cabeçalho CF-Connecting-IP só é considerado quando CONFIAR_IP_ENCAMINHADO estiver habilitado e o tráfego chegar pela borda confiável da hospedagem. Não use X-Forwarded-For como fonte única de IP para decisões de segurança.
