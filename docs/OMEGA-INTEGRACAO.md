# Integracao de commits Omega

## Rota

`POST /api/v1/armazenamento/commits`

A rota e protegida pelo middleware Gateway padrao. Requer:

- Aplicativo autenticado: `vault`.
- Permissao geral: `gateway:acessar`.
- Permissao de servico: `omega:commit:all`.
- JWT HS256 valido, nao revogado e com emissor/audiencia corretos.
- Assinatura Ed25519 versao 1, chave publica registrada no Alpha Core, data dentro da janela e nonce ainda nao utilizado.

A chave privada de servico do Omega deve ser independente das chaves privadas dos usuarios. O Alpha Core nunca recebe essa semente.

## Corpo

```json
{
  "account_id": "sujeito-da-conta",
  "idempotency_key": "omega-commit-000000000001",
  "manifest_hash": "64 caracteres hexadecimais BLAKE3",
  "manifest": {
    "file_id": "arquivo-logico",
    "file_name": "documento.bin",
    "content_type": "application/octet-stream",
    "size": 123,
    "chunks": []
  },
  "created_at_unix": 1800000000
}
```

O Alpha Core valida formato e limites do envelope e persiste o manifesto sem receber chunks, plaintext ou chaves de criptografia.

## Persistencia e idempotencia

A colecao `commits_omega` e criada automaticamente. O indice unico `omega_commit_idempotencia` usa `account_id` e `idempotency_key`.

- Primeira confirmacao: `200`, `confirmado=true`, `repetido=false`.
- Repeticao com o mesmo hash: `200`, `confirmado=true`, `repetido=true`.
- Mesma chave com outro hash: `409 idempotency_conflict`.
- Conta, chave, hash ou manifesto invalidos: `400`.
- Banco indisponivel: `503`.

O Alpha Core e a autoridade de metadados logicos. Omega permanece responsavel pelos bytes cifrados e pelo indice fisico.

## Provisionamento da identidade de servico

Antes de habilitar callbacks em producao, o administrador deve:

1. Registrar no Alpha Core a chave publica Ed25519 correspondente a `ALPHA_CORE_SIGNING_SEED_BASE64`, no aplicativo `vault`, usando o identificador definido em `ALPHA_CORE_KEY_ID`.
2. Permitir a versao informada por `ALPHA_CORE_VERSION`.
3. Emitir um JWT de servico para o aplicativo `vault`, com o mesmo `chave_id`, emissor e audiencia do Alpha Core e permissoes `gateway:acessar` e `omega:commit:all`.
4. Configurar no Omega `ALPHA_CORE_TOKEN`, `ALPHA_CORE_KEY_ID`, `ALPHA_CORE_SIGNING_SEED_BASE64`, `ALPHA_CORE_COMMIT_URL` e `OMEGA_JWT_SECRET`.
5. Manter a chave privada apenas no segredo do servico Omega; registrar somente a chave publica no Alpha Core.

O JWT de servico e a chave privada nao devem ser reutilizados por clientes nem por outros aplicativos. A identidade possui autoridade para registrar commits de qualquer conta e deve ser tratada como credencial privilegiada.

## Testes

A CI valida formatacao, lint e testes unitarios de validacao de envelope. A validacao operacional completa exige um JWT de servico real, uma chave publica registrada e uma chamada autenticada contra o Alpha Core conectado ao MongoDB de teste.
