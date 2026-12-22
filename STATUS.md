# Status do Alpha Core — Integracao com Omega

Data da validacao: 2026-12-22

## Estado

O suporte do Alpha Core aos entregaveis da Fase 4 do Omega esta implementado e validado. A Fase 4 do motor esta em 100% (80% funcional acumulado). Este documento registra os contratos e mecanismos do Alpha Core para seguranca operacional e recuperacao; nao declara uma fase propria do Alpha Core.

## Checkpoint estritamente fail-closed

- Historico append-only de referencias em `omega_referencias_eventos`.
- Checkpoint `eventos_v1` em `omega_referencias_meta`, com `event_count`, `last_sequence` e `rolling_hash` BLAKE3.
- Campo ausente, tipo invalido, hash divergente, contagem divergente ou ultima sequencia divergente retorna erro e bloqueia verificacao de orfaos/GC e operacoes dependentes.
- O checkpoint nao e reinicializado silenciosamente. Se `eventos_v1` estiver ausente enquanto houver eventos anteriores, a inicializacao/reconstrucao falha fechada.
- A sequencia de eventos permanece append-only. A ordenacao logica da visao usa `updated_at_unix` e `sequence` como desempate, sem reescrever sequencias nem abrir uma janela de checkpoint inconsistente.

## Geracao atomica e coordenacao distribuida

- A visao materializada usa `generation_id`; toda a nova geracao e escrita sem apagar a geracao ativa.
- Depois da materializacao completa e de uma segunda validacao BLAKE3 do checkpoint, `active_generation` e `active_generation_count` sao publicados atomicamente em `omega_referencias_meta`.
- `verificar_referencias_lote()` filtra estritamente pela geracao ativa, valida a contagem materializada e falha fechado se a geracao ou sua contagem estiver ausente/inconsistente.
- Geracoes anteriores permanecem disponiveis para consultas que iniciaram antes da promocao, evitando que leitores observem uma colecao vazia ou parcial.
- A colecao `omega_locks` implementa lock distribuido com `find_one_and_update` atomico e expiracao por timestamp. Escritas locais sao serializadas; reconstrucao, ordenacao logica e operacoes de escrita coordenam-se entre instancias.

## Higiene e testes

- `DocumentoEvento`, `DocumentoDelta` e `DocumentoInscricao` nao usam `#[allow(dead_code)]`; campos persistidos relevantes sao lidos e validados nos fluxos reais.
- Teste MongoDB remove `rolling_hash`, `event_count` e `last_sequence` individualmente e confirma falha fechada; tambem remove/adultera `active_generation` e sua contagem e confirma bloqueio do GC.
- Teste concorrente executa reconstrucao real enquanto consultas de verificacao de orfaos confirmam que todas as referencias permanecem visiveis antes e depois da promocao.
- Teste com duas instancias confirma exclusao mutua, expiracao do lock e fencing do proprietario anterior.
- Teste de reconciliacao historica comprova que um commit persistido sem evento pode ser reconstruido sem sobrepor tombstone mais recente.
- E2E usa o binario Omega real, servidor HTTP Alpha Core real, MongoDB descartavel, autenticacao/assinatura Ed25519, callback persistido e remocao fisica do packfile.
- O workflow executa todos os testes `--ignored` com MongoDB, alem dos testes gerais e do E2E.

## Evidencias aprovadas

- [GitHub Actions 51091089482](https://github.com/korczaktech/Alpha-Core/actions/runs/51091089482), commit `c2957bd068a30ff1616bffa438d2faa4ef62acd007af7556fcd6275868bfdab7`: Rustfmt, Clippy, testes gerais, testes MongoDB explicitos, todos os testes `--ignored`, reconstrucao concorrente, lock distribuido, checkpoint degradado, reconciliacao historica, E2E Omega -> Alpha Core -> MongoDB -> remocao fisica do packfile, callback HTTP e build release aprovados.
- [GitHub Actions 51085855878 — KZ-Vault/Omega](https://github.com/korczaktech/KZ-Vault/actions/runs/51085855878), commit `62ad7bbf591766a5a8554091ccf8d3e17864406d60af917ebe52f99307d57f09`: Rustfmt, Clippy, testes do workspace, verificacao WebAssembly e testes das quatro janelas de crash/leases aprovados.

Nenhuma funcionalidade da Fase 5 foi antecipada nesta entrega.
