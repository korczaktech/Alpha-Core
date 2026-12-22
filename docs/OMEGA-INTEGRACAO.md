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

O Alpha Core valida formato, limites e o BLAKE3 do JSON canonico recebido e persiste o manifesto sem receber chunks, plaintext ou chaves de criptografia.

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


## Introspeccao de tokens de cliente

`POST /api/v1/gateway/introspect` recebe o JWT do cliente, aplicativo, versao e identificador da chave. A rota exige identidade de servico `vault` com `omega:auth:validate`. O Alpha Core valida assinatura HS256, emissor, audiencia, expiracao, revogacao, aplicativo, versao permitida e chave cadastrada. A resposta retorna sujeito, aplicativo, chave, permissoes e expiracao; Omega mantem cache local por no maximo 30 segundos.

O segredo HS256 permanece somente no Alpha Core. Omega nao recebe nem armazena esse segredo.

## Emissao do token de servico

`POST /api/v1/privado/armazenamento/servico/token` e uma rota administrativa que exige sessao de fundador confirmada no MongoDB e permissao `identidade:gerenciar`. O corpo recebe `identificador_chave` e `versao_aplicativo`. A rota confirma que a chave publica e a versao estao cadastradas para `vault` em `configuracao_sistema` e emite um JWT de 30 dias com:

- `gateway:acessar`
- `omega:commit:all`
- `omega:auth:validate`

A chave publica do servico deve estar previamente registrada no documento `configuracao_sistema` (`_id: "principal"`) nos campos `chaves_aplicativos.vault` e `versoes_aplicativos.vault`. A chave privada correspondente fica somente no ambiente do Omega. O endpoint retorna o JWT uma unica vez; ele nao persiste o valor bruto no MongoDB.

O token e privilegiado porque pode registrar commits de qualquer conta e consultar a validade de tokens de clientes. A chave deve ser exclusiva do processo Omega e rotacionada quando houver suspeita de exposicao.


### Registro da chave publica no MongoDB

No banco `KOS`, colecao `configuracao_sistema`, documento `_id: "principal"`, adicione a chave publica e a versao sem sobrescrever as demais versoes:

```javascript
db.configuracao_sistema.updateOne(
  { _id: "principal" },
  {
    $set: {
      "chaves_aplicativos.vault.omega-server-01": "<CHAVE_PUBLICA_ED25519_BASE64>"
    },
    $addToSet: {
      "versoes_aplicativos.vault": "1.0.0"
    }
  }
)
```

Depois reinicie o Alpha Core para que a configuracao central seja carregada em memoria. Use o mesmo identificador `omega-server-01` em `ALPHA_CORE_KEY_ID` e na chamada de emissao do token.
