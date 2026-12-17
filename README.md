# Alpha Core

Núcleo central do ecossistema K-HUB, desenvolvido em **100% Rust** pela Korczak Technologies.

O Alpha Core centraliza autenticação, autorização, roteamento de eventos, sincronização incremental e telemetria. Os aplicativos do K-HUB não se comunicam diretamente entre si: a comunicação entre eles passa pelo Alpha Core.

## Estado do projeto

- [ ] Fase 0 — Fundação e infraestrutura (estrutura inicial criada; validação da CI pendente)
- [ ] Fase 1 — Porteiro, Gateway e Segurança
- [ ] Fase 2 — Roteador de Eventos e Barramento
- [ ] Fase 3 — Delta Sync e Sincronização
- [ ] Fase 4 — Telemetria e Governança Privada
- [ ] Fase 5 — Identidade, Segurança Avançada e Consolidação

A Fase 0 prepara o repositório e a automação. Ela ainda não entrega um servidor HTTP, autenticação, integração operacional com MongoDB ou implantação funcional no Render.

## Requisitos

- Rust stable (toolchain definida em `rust-toolchain.toml`)
- Cargo
- Git

## Desenvolvimento local

```bash
cp .env.example .env
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-targets --all-features
cargo build --workspace --release
```

O arquivo `.env` é local e não deve ser versionado. Configure segredos reais somente no gerenciador de variáveis do ambiente de execução.

## Estrutura

```text
.
├── .github/workflows/ci.yml
├── docs/
│   ├── ARCHITECTURE.md
│   ├── ENVIRONMENT.md
│   └── PHASE-0.md
├── src/
│   ├── lib.rs
│   └── main.rs
├── .env.example
├── .gitignore
├── Cargo.lock
├── Cargo.toml
├── rust-toolchain.toml
└── rustfmt.toml
```

## Infraestrutura planejada

- Backend: Render (plano Free, conforme a arquitetura inicial).
- Banco de dados: MongoDB Atlas (plano Free, conforme a arquitetura inicial).
- Website temporário de testes: projeto separado, planejado para GitHub Pages.
- Aplicativo administrativo privado: Android.

A implantação do backend será configurada quando existir um servidor HTTP funcional. Não há credenciais ou endpoints administrativos neste repositório.

## Documentação

- [Arquitetura](docs/ARCHITECTURE.md)
- [Ambiente e variáveis](docs/ENVIRONMENT.md)
- [Critérios da Fase 0](docs/PHASE-0.md)
