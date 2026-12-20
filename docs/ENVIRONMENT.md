# Ambiente e configuração

## Bootstrap do serviço

O MongoDB é a fonte única das configurações operacionais, identidades, aplicativos, chaves públicas, permissões, sessões, revogações, auditoria e credenciais de recuperação.

| Variável | Obrigatória | Uso |
|---|---|---|
| MONGODB_URI | Sim | URI TLS do MongoDB Atlas e credencial de bootstrap para conectar ao banco |
| MONGODB_BANCO | Não | Banco utilizado pelo núcleo; padrão `Alphacore` |
| BIND_ADDR | Não | Endereço HTTP de escuta; padrão `0.0.0.0:10000` |
| LOG_LEVEL | Não | Nível de log do processo; padrão `info` |

O processo não lê segredos JWT, versões, chaves, permissões, origens CORS, fundadores ou limites operacionais de variáveis de ambiente. Esses dados são carregados do documento `configuracao_sistema`, com identificador `principal`. Na primeira inicialização, um segredo JWT aleatório é gerado e persistido no MongoDB.

O segredo JWT é cifrado com ChaCha20-Poly1305. A chave de cifragem é derivada da URI exata de conexão MongoDB. Portanto, uma rotação de `MONGODB_URI` exige re-cifrar o segredo enquanto a URI anterior ainda estiver disponível; não substitua a URI sem planejar essa migração.

## Configuração central no MongoDB

A coleção `configuracao_sistema` mantém:
- segredo JWT cifrado, emissor e audiência;
- versões autorizadas por aplicativo e chaves públicas;
- origens CORS;
- limites e janelas de requisição;
- tolerância e compatibilidade do protocolo de assinatura;
- identificador do aplicativo administrativo e sujeitos fundadores;
- parâmetros de telemetria.

As coleções `identidades_*` mantêm chaves, fundadores, permissões, sessões, hashes de JWT, revogações, nonces, auditoria e credenciais de recuperação. Eventos, inscrições, deltas, heartbeats e métricas agregadas também são persistidos no MongoDB.

As variáveis antigas `CHAVE_TOKEN`, `ALPHA_CORE_RECOVERY_TOKEN`, `VERSOES_APLICATIVOS`, `CHAVES_PUBLICAS_APLICATIVOS`, `ORIGENS_PERMITIDAS` e `SUJEITOS_FUNDADORES` não são mais lidas pelo processo. Elas podem ser removidas do Render depois da confirmação de que o deploy que contém essa versão está ativo. A aplicação precisa somente de `MONGODB_URI` e, opcionalmente, `MONGODB_BANCO` como dados de bootstrap; `BIND_ADDR` e `LOG_LEVEL` são ajustes do processo HTTP.

## Recuperação do fundador

Emita uma credencial de recuperação localmente:

    cargo run --release -- gerar-credencial-recuperacao

O comando conecta ao MongoDB configurado, grava somente o hash da credencial, define validade de 30 dias e exibe o valor bruto uma única vez. Guarde-o em um gerenciador seguro. O valor bruto nunca deve ser enviado ao repositório, ao chat ou a logs.

Gere uma nova chave Ed25519 para o dispositivo administrativo:

    cargo run --release -- gerar-chave-recuperacao

Guarde a semente privada fora do repositório. Envie somente a chave pública e a credencial de uso único ao endpoint `POST /api/v1/identidades/recuperar-fundador`. A recuperação registra a nova chave, revoga as chaves e sessões anteriores e emite um JWT vinculado a uma sessão persistida no MongoDB.

## Segurança e operação

- Nunca faça commit de `.env`, tokens, senhas, certificados privados ou URI com credenciais.
- Não exponha `MONGODB_URI` ao frontend ou a aplicativos clientes.
- Não registre JWTs, credenciais de recuperação, assinaturas completas ou chaves privadas em logs.
- Use um usuário MongoDB com permissões mínimas sobre o banco `Alphacore`.
- A assinatura Ed25519 privada permanece no dispositivo do aplicativo; o servidor recebe somente a chave pública.
- A assinatura Ed25519 das respostas do servidor está desativada nesta versão.
- O serviço usa `/saude` como rota de health check.
- Não use `X-Forwarded-For` como fonte única de IP para decisões de segurança.
