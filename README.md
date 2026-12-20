# Alpha Core

Nucleo central do ecossistema K-HUB, desenvolvido em 100% Rust pela Korczak Technologies.

Os aplicativos do K-HUB nao se comunicam diretamente entre si. O Alpha Core centraliza autenticacao, autorizacao, roteamento de eventos e sincronizacao incremental. O servico armazena metadados e alteracoes leves; nao processa documentos, planilhas ou arquivos binarios.

## Estado do projeto

- [x] Fase 0 — Estrutura inicial do projeto e automacao criada
- [ ] Fase 0 — Validacao completa da fundacao
- [x] Fase 1 — Implementacao inicial do Porteiro, Gateway e Seguranca
- [ ] Fase 1 — Validacao automatizada e operacional
- [x] Fase 2 — Implementacao inicial do Roteador de Eventos e Barramento
- [ ] Fase 2 — Validacao automatizada e operacional
- [x] Fase 3 — Implementacao inicial do Delta Sync
- [ ] Fase 3 — Validacao automatizada e operacional
- [x] Fase 4 — Implementacao inicial da Telemetria e Governanca Privada
- [ ] Fase 4 — Validacao automatizada e operacional
- [x] Fase 5 — Implementacao de identidade, seguranca avancada e consolidacao
- [ ] Fase 5 — Validacao operacional e integracao dos clientes

## Tecnologias

- Rust stable 1.88 ou superior.
- Axum para API HTTP.
- JWT HS256 e Ed25519 para autenticacao e assinatura.
- Tokio para execucao assincrona.
- MongoDB Atlas para persistencia.
- Docker e Render para empacotamento e hospedagem.

## Configuracao

1. Copie o arquivo de exemplo de ambiente para .env.
2. Configure MONGODB_URI e MONGODB_BANCO como bootstrap de conexao.
3. Na primeira inicializacao, a configuracao de seguranca e migrada/criada em `configuracao_sistema` no MongoDB.
4. Versoes, chaves publicas, fundadores, permissoes e origens passam a ser administrados no MongoDB.

Os valores do arquivo de exemplo sao ilustrativos e precisam ser substituidos antes da inicializacao. Segredos nao devem ser enviados ao repositorio ou ao chat.

## Comandos

    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo test --workspace --all-targets --all-features
    cargo build --release
    cargo run
    cargo run --release -- gerar-chave-recuperacao
    cargo run --release -- gerar-credencial-recuperacao

## Rotas

| Metodo | Rota | Funcao |
|---|---|---|
| GET | /saude | Verifica se o processo HTTP esta respondendo |
| POST | /api/v1/gateway/verificar | Valida identidade, permissao e acesso |
| POST | /api/v1/eventos/inscricoes | Registra os tipos de evento aceitos |
| POST | /api/v1/eventos | Publica um evento |
| POST | /api/v1/eventos/receber | Retira entregas pendentes |
| POST | /api/v1/eventos/{id}/confirmar | Confirma uma entrega |
| POST | /api/v1/eventos/{id}/falhar | Agenda nova tentativa |
| POST | /api/v1/sincronizacao/inscricoes | Registra os recursos acompanhados |
| POST | /api/v1/sincronizacao/deltas | Publica uma alteracao incremental |
| POST | /api/v1/sincronizacao/consultar | Consulta alteracoes posteriores ao cursor |
| POST | /api/v1/telemetria/heartbeat | Registra atividade do aplicativo autenticado |
| POST | /api/v1/privado/telemetria/resumo | Consulta metricas agregadas (fundador) |
| POST | /api/v1/privado/telemetria/saude | Consulta saude do servico e aplicativos (fundador) |
| POST | /api/v1/privado/telemetria/auditoria | Consulta auditoria agregada (fundador) |
| POST | /api/v1/privado/governanca/configuracao | Consulta políticas centrais e resumo do cofre (permissão governanca:ler) |
| POST | /api/v1/privado/identidades/chaves/registrar | Cadastra chave publica (fundador) |
| POST | /api/v1/privado/identidades/chaves/revogar | Revoga chave publica (fundador) |
| POST | /api/v1/privado/identidades/chaves/consultar | Consulta chaves (fundador) |
| POST | /api/v1/privado/identidades/tokens/revogar | Revoga token por jti (fundador) |
| POST | /api/v1/identidades/login | Autentica fundador com assinatura Ed25519 e cria sessao JWT persistida por hash no MongoDB |
| POST | /api/v1/identidades/recuperar-fundador | Recupera acesso e rotaciona a chave do fundador usando credencial de uso unico do MongoDB |
| GET | /api/v1/identidades/chave-servidor | Publica chave de verificacao do servidor (desativada nesta versão) |
| GET | /api/v1/identidades/criptografia | Informa perfil criptografico |

## Seguranca

- Todas as rotas autenticadas de aplicativos passam pelo Gateway; health e descoberta criptografica sao publicas, enquanto a recuperacao do fundador exige credencial de uso unico do MongoDB.
- O token precisa corresponder ao aplicativo informado e possuir permissao especifica.\n- O login administrativo nao usa senha: exige assinatura Ed25519 por chave ativa vinculada ao sujeito fundador no MongoDB.\n- O JWT emitido e devolvido ao dispositivo, mas o MongoDB armazena somente SHA-256 do token, `jti`, validade e estado da sessao.
- A versao precisa estar explicitamente permitida.
- A requisicao precisa ser assinada com chave privada Ed25519 correspondente a uma chave publica cadastrada.
- Assinaturas antigas e nonces repetidos sao recusados.
- O Cofre de Identidade persiste chaves por aplicativo, revogacoes JWT e nonces atomicos.
- Eventos e confirmacoes sao isolados pelo sujeito autenticado.
- A assinatura Ed25519 das respostas do servidor está desativada nesta versão; sementes privadas de servidor não são armazenadas em texto claro no MongoDB.
- O protocolo usa dominios de assinatura versionados; clientes novos enviam x-versao-assinatura: 1.
- A compatibilidade legada e controlada pelo documento `configuracao_sistema` no MongoDB e pode ser desativada centralmente.
- O segredo JWT, as versões e as configurações de autenticação são carregados da coleção `configuracao_sistema` no MongoDB.
- ML-DSA-65 esta apenas previsto, nao habilitado.
- Limites independentes sao aplicados por IP e conta.
- O corpo da requisicao possui tamanho maximo configuravel.
- CORS usa lista explicita de origens.
- A rota publica de saude nao disponibiliza dados administrativos.
- Telemetria e auditoria sao agregadas em memoria e persistidas em lotes; sujeitos, corpos, tokens, assinaturas e IPs nao sao persistidos por esse modulo.
- Os endpoints privados exigem aplicativo administrativo, sujeito fundador cadastrado e permissao especifica.
- Eventos e deltas sao persistidos no MongoDB Atlas e possuem indices de idempotencia e expiracao.
- Os aplicativos recebem somente eventos e deltas destinados a eles.

Cada instalacao deve usar sua propria chave privada protegida pelo sistema operacional. O servidor recebe apenas a chave publica correspondente.

## Documentacao

- docs/ARCHITECTURE.md
- docs/ENVIRONMENT.md\n- docs/LOGIN.md
- docs/PHASE-0.md
- docs/FASE-1.md
- docs/FASE-2.md
- docs/FASE-3.md
- docs/FASE-4.md
- docs/FASE-5.md
