# Alpha Core

Nucleo central do ecossistema K-HUB, desenvolvido em 100% Rust pela Korczak Technologies.

Os aplicativos do K-HUB nao se comunicam diretamente entre si. O Alpha Core centraliza a entrada das requisicoes e sera responsavel pelo roteamento de eventos, sincronizacao incremental e telemetria.

## Estado do projeto

- [x] Fase 0 — Estrutura inicial do projeto e automacao criada
- [ ] Fase 0 — Validacao completa da fundacao
- [x] Fase 1 — Implementacao inicial do Porteiro, Gateway e Seguranca
- [ ] Fase 1 — Validacao automatizada e operacional
- [x] Fase 2 — Implementacao do Roteador de Eventos e Barramento
- [ ] Fase 2 — Validacao automatizada e operacional
- [ ] Fase 3 — Delta Sync e Sincronizacao
- [ ] Fase 4 — Telemetria e Governanca Privada
- [ ] Fase 5 — Identidade, Seguranca Avancada e Consolidacao

## Tecnologias

- Rust stable.
- Axum para API HTTP.
- JWT HS256 para tokens de acesso.
- Ed25519 para assinatura de requisicoes.
- Tokio para execucao assincrona.
- Docker para empacotamento.
- Render para hospedagem planejada.

## Requisitos

- Rust stable 1.88 ou superior.
- Cargo.
- Git.

## Configuracao local

1. Copie o arquivo de exemplo de ambiente para .env.
2. Gere um segredo aleatorio com pelo menos 32 bytes para CHAVE_TOKEN.
3. Cadastre as versoes permitidas em VERSOES_APLICATIVOS.
4. Cadastre as chaves publicas Ed25519 em CHAVES_PUBLICAS_APLICATIVOS.
5. Configure as origens web autorizadas em ORIGENS_PERMITIDAS, se houver clientes de navegador.

O exemplo de configuracao contem valores ilustrativos e precisa ser substituido antes da inicializacao.

## Comandos

    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    cargo test --workspace --all-targets --all-features
    cargo build --release
    cargo run

## Rotas da Fase 1 e 2

| Metodo | Rota | Funcao |
|---|---|---|
| GET | /saude | Verifica se o processo HTTP esta respondendo |
| POST | /api/v1/gateway/verificar | Valida identidade, permissao e acesso do aplicativo |
| POST | /api/v1/eventos/inscricoes | Registra os tipos de evento aceitos pelo aplicativo |
| POST | /api/v1/eventos | Publica um evento para os aplicativos inscritos |
| POST | /api/v1/eventos/receber | Retira entregas pendentes do aplicativo autenticado |
| POST | /api/v1/eventos/{id}/confirmar | Confirma o recebimento de uma entrega |
| POST | /api/v1/eventos/{id}/falhar | Agenda nova tentativa de entrega |

## Seguranca

- O servidor exige JWT valido.
- O token precisa corresponder ao aplicativo informado.
- A versao precisa estar explicitamente permitida.
- A requisicao precisa ser assinada com chave privada Ed25519 correspondente a uma chave publica cadastrada.
- Assinaturas antigas e nonces repetidos sao recusados.
- Limites independentes sao aplicados por IP e conta.
- O corpo da requisicao possui tamanho maximo configuravel.
- CORS usa lista explicita de origens.
- O endpoint de saude nao disponibiliza dados administrativos.\n- O barramento persiste eventos e inscricoes no MongoDB Atlas.\n- Entregas sao reservadas atomicamente e confirmadas pelo aplicativo destinatario.\n- Acesso ao barramento exige a permissao eventos:acessar.

As chaves privadas dos aplicativos nao devem ser embutidas como segredo compartilhado em todos os binarios. Cada instalacao deve usar sua propria chave privada protegida pelo sistema operacional. O servidor recebe apenas a chave publica correspondente.

## Implantacao

O Dockerfile e o render.yaml preparam o servico para o Render. Antes de implantar, configure os segredos e os registros de versoes e chaves publicas no ambiente do servico.

A Fase 2 utiliza MongoDB Atlas para persistencia do barramento. O cadastro persistente de identidades, chaves e revogacoes sera definido nas fases posteriores.

## Documentacao

- docs/ARCHITECTURE.md
- docs/ENVIRONMENT.md
- docs/PHASE-0.md
- docs/FASE-1.md\n- docs/FASE-2.md
