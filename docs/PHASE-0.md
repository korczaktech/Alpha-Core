# Fase 0 — Fundação e infraestrutura

## Objetivo

Preparar uma base Rust reproduzível, documentada e automatizada para o desenvolvimento do Alpha Core.

## Entregas

- [x] Repositório e pacote Cargo inicializados.
- [x] Toolchain Rust stable definida.
- [x] Binário e biblioteca mínimos criados.
- [x] Convenções de formatação definidas.
- [x] Arquivos locais e segredos ignorados pelo Git.
- [x] Modelo de variáveis de ambiente documentado.
- [x] Arquitetura e limites entre módulos documentados.
- [x] Estratégia inicial para MongoDB Atlas documentada.
- [x] Estratégia de hospedagem Render documentada.
- [x] Pipeline de CI para fmt, Clippy e testes criado.
- [x] Testes unitários básicos da fundação adicionados.

## Critérios de aceite

1. Cargo reconhece o pacote e resolve o workspace.
2. `cargo fmt --all -- --check` termina sem diferenças.
3. `cargo clippy --workspace --all-targets --all-features -- -D warnings` termina sem avisos.
4. `cargo test --workspace --all-targets --all-features` passa.
5. `cargo build --release` gera o binário.
6. A CI executa os mesmos controles em push para main e em pull requests.
7. Nenhum segredo real está versionado.
8. Documentação não afirma que módulos futuros já estão implementados.

## Fora do escopo da Fase 0

- Gateway HTTP e endpoints.
- Autenticação, tokens, assinaturas e rate limiting.
- Conexão operacional com MongoDB.
- Barramento e filas de eventos.
- Delta Sync.
- Telemetria operacional.
- Cofre de identidade e PQC.
- Deploy de produção.
- Website temporário e aplicativo Android.

## Validação pendente

A criação dos arquivos no GitHub não equivale à execução dos comandos de compilação. A CI do GitHub Actions e/ou a execução local deve confirmar os critérios técnicos antes de marcar a fase como validada.
