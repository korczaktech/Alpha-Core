# Contrato de integridade e GC do Omega

## Historico de referencias

O Alpha Core mantem o historico append-only em `omega_referencias_eventos` e o checkpoint em `omega_referencias_meta`, documento `_id: "eventos_v1"`.

Campos de checkpoint:

- `event_count`: quantidade exata de eventos persistidos.
- `last_sequence`: maior sequencia logica persistida.
- `rolling_hash`: digest BLAKE3 hexadecimal com 64 caracteres.
- `integrity_version`: versao do formato de integridade.
- `reordering`: marcador persistente para recuperar uma reordenacao interrompida.

## Calculo do rolling hash

Os eventos sao percorridos por `sequence: 1` e `_id: 1`. Para cada evento, os campos deterministas sao serializados em tupla JSON nesta ordem:

1. `sequence`
2. `_id`
3. `account_id`
4. `file_id`
5. `manifest_hash`
6. `cas_ids`
7. `updated_at_unix`
8. `deleted`

O acumulador comeca em 32 bytes zero. Cada passo calcula BLAKE3 sobre os 32 bytes do hash anterior concatenados com os bytes JSON do evento. O resultado final e armazenado em `rolling_hash` com `hex::encode`.

A inicializacao e as operacoes de verificacao comparam quantidade, ultima sequencia e rolling hash. Alteracao de conteudo com contagem e sequencia inalteradas, perda de evento ou divergencia de ordem resulta em erro e bloqueia a verificacao de orfaos.

## Reconstrucao historica

Commits persistidos sem evento correspondente sao reconciliados a partir de `created_at_unix`. Quando ha reconciliacao, os eventos sao ordenados por `updated_at_unix` e `_id`, de forma deterministica, antes da materializacao de `omega_referencias`.

A reordenacao e staged: o Alpha Core grava `reordering: true`, move sequencias para valores temporarios negativos, atribui sequencias positivas na ordem historica, sincroniza o contador global e atualiza o checkpoint. O ultimo passo remove o marcador. Na inicializacao, um marcador ou sequencia temporaria pendente provoca nova execucao idempotente do estagio.

Quando a quantidade do checkpoint indica evento ausente, a reconciliacao precisa reconstruir exatamente a contagem, ultima sequencia e rolling hash anteriores; se o resultado nao corresponder, o processo falha fechado. Tombstones posteriores permanecem depois dos commits antigos e mantem a referencia excluida na visao materializada.

## Verificacao de orfaos

O Omega chama `POST /api/v1/armazenamento/gc/verify-orphans` em lotes de ate 256 CAS. O endpoint exige autenticacao e assinatura Ed25519 do servico, valida o checkpoint antes de consultar referencias e retorna os CAS ainda referenciados. Falha de integridade ou indisponibilidade impede o Omega de remover dados.

## Testes executados na CI

- `rolling_hash_detecta_adulteracao_e_bloqueia_gc`: altera `manifest_hash` sem mudar contagem ou sequencia; a validacao e a verificacao de orfaos falham.
- `reconciliacao_reinsere_commit_antigo_antes_de_tombstone_recente`: remove o evento do commit antigo, reconecta, reconcilia e comprova que o tombstone mais recente continua ativo.
- `omega_end_to_end_real_com_alpha_mongodb_e_remocao_packfile`: sobe Omega real e o servidor HTTP do Alpha Core com MongoDB descartavel, autentica com Ed25519/JWT, confirma callback, remove referencia, espera a lease expirar, executa GC pelo HTTP e verifica a remocao fisica do packfile.

Execucao aprovada: [GitHub Actions 51075570355](https://github.com/korczaktech/Alpha-Core/actions/runs/51075570355).
