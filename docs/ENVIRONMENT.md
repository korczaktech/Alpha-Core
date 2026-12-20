# Ambiente e configuração

## Bootstrap do serviço

O Alpha Core usa o MongoDB como fonte central de configuração, identidade e autorização. As únicas variáveis de ambiente necessárias para localizar o banco são:

| Variável | Obrigatória | Uso |
|---|---|---|
| MONGODB_URI | Sim | URI TLS do MongoDB Atlas; segredo de bootstrap que permite ao processo conectar ao banco |
| MONGODB_BANCO | Não | Banco utilizado pelo núcleo; padrão `Alphacore` |
| BIND_ADDR | Não | Endereço HTTP de escuta; padrão `0.0.0.0:10000` |
| LOG_LEVEL | Não | Nível de log do processo; padrão `info` |

As demais configurações de autenticação e operação são carregadas da coleção `configuracao_sistema`. No primeiro início, o código migra os valores legados disponíveis no ambiente/arquivos para essa coleção. Se não houver segredo JWT legado, um segredo aleatório persistente é gerado e gravado no MongoDB.

## Configuração central no MongoDB

A coleção `configuracao_sistema`, documento `_id: "principal"`, mantém:
- segredo de assinatura e validação JWT;
- emissor e audiência dos tokens;
- versões autorizadas por aplicativo;
- origens CORS;
- limites e janelas de requisição;
- tolerância e compatibilidade do protocolo de assinatura;
- identificador do aplicativo administrativo;
- parâmetros de telemetria.

As chaves públicas de instalações ficam em `identidades_chaves`. Os fundadores e suas permissões ficam em `identidades_fundadores`. Sessões, hashes de JWT, revogações, nonces, auditoria e credenciais de recuperação ficam nas respectivas coleções `identidades_*`.

As variáveis antigas `CHAVE_TOKEN`, `VERSOES_APLICATIVOS`, `CHAVES_PUBLICAS_APLICATIVOS`, `ORIGENS_PERMITIDAS`, `SUJEITOS_FUNDADORES`, `EMISSOR_TOKEN`, `AUDIENCIA_TOKEN` e os parâmetros operacionais são somente fontes de migração inicial. Depois de confirmar que `configuracao_sistema` foi criada e validada, elas podem ser removidas do Render.

A credencial legada `ALPHA_CORE_RECOVERY_TOKEN`, se existir durante a migração, é armazenada somente como hash em `identidades_recuperacoes`. Depois de confirmar a migração, remova essa variável do Render. Novas credenciais são emitidas pelo comando local:

    cargo run --release -- gerar-credencial-recuperacao

O comando conecta ao mesmo MongoDB definido por `MONGODB_URI`, grava somente o hash, emite uma credencial de uso único e validade de 30 dias e mostra o valor bruto uma única vez. Guarde-o em um gerenciador seguro.

## Chaves de assinatura

Cada instalação de aplicativo possui seu próprio par Ed25519. A chave privada fica no dispositivo e nunca é enviada ao servidor nem armazenada no MongoDB; somente a chave pública é registrada em `identidades_chaves`.

Gere um par de recuperação com:

    cargo run --release -- gerar-chave-recuperacao

Guarde a semente privada fora do repositório. Envie apenas a chave pública ao endpoint de recuperação.

A assinatura das respostas do servidor está desativada nesta versão. A semente privada Ed25519 do servidor não é persistida em texto claro no MongoDB nem lida de variável de ambiente.

## Segurança e operação

- Nunca faça commit de `.env`, tokens, senhas, certificados privados ou URI com credenciais.
- Não exponha `MONGODB_URI` ao frontend ou a aplicativos clientes.
- Não registre JWTs, credenciais de recuperação, assinaturas completas ou chaves privadas em logs.
- Use um usuário MongoDB com permissões mínimas sobre o banco `Alphacore`.
- A URI real do MongoDB permanece apenas no ambiente de execução, pois é necessária para o bootstrap da conexão.
- O serviço usa `/saude` como rota de health check.
- Não use `X-Forwarded-For` como fonte única de IP para decisões de segurança.
