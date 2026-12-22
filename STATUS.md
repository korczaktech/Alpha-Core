# Status do Alpha Core — Integracao com Omega

Data da validacao: 2026-12-22

## Estado

O suporte do Alpha Core aos entregaveis da Fase 4 do Omega esta implementado e validado. O Alpha Core nao declara uma fase propria do motor Omega; este documento registra os contratos e mecanismos pelos quais participa da seguranca operacional e recuperacao do armazenamento.

## Entregaveis

- Historico append-only de referencias em `omega_referencias_eventos`.
- Checkpoint `eventos_v1` em `omega_referencias_meta`, com `event_count`, `last_sequence`, `rolling_hash` BLAKE3 hexadecimal de 64 caracteres e marcador recuperavel de reordenacao.
- Hash encadeado deterministico sobre sequencia, identificador, conta, arquivo, hash do manifesto, CAS, timestamp logico e estado de exclusao.
- Validacao integral do checkpoint durante inicializacao, reconstrucoes e operacoes que alteram referencias. Divergencias bloqueiam a verificacao de orfaos.
- Reconciliacao de commits persistidos sem evento correspondente, ordenada pelo timestamp logico, preservando tombstones posteriores.
- Endpoint autenticado `POST /api/v1/armazenamento/gc/verify-orphans`, consumido pelo Omega em lotes.
- Testes MongoDB para adulteracao de evento com contagem/sequencia inalteradas e para recuperacao de commit antigo antes de tombstone recente.
- Teste E2E com o binario Omega real, servidor HTTP do Alpha Core, MongoDB descartavel, assinatura Ed25519, token de servico, callback persistido, exclusao de referencia, lease expirada e remocao fisica do packfile.

## Evidencias aprovadas

- [GitHub Actions 51075570355](https://github.com/korczaktech/Alpha-Core/actions/runs/51075570355): Rustfmt, Clippy, testes gerais, testes MongoDB executados explicitamente, E2E real, callback HTTP autenticado e build release aprovados.
- [GitHub Actions 51076113004 — KZ-Vault/Omega](https://github.com/korczaktech/KZ-Vault/actions/runs/51076113004): testes de concorrencia upload/GC/commit, deduplicacao protegida por lease, Clippy, testes do workspace e WebAssembly aprovados.
