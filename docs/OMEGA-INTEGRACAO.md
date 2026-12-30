# Integracao de commits Omega

## Rota

`POST /api/v1/armazenamento/commits`

A rota e protegida pelo middleware Gateway padrao. O callback do servidor Omega usa assinatura Ed25519 V1, com a chave de idempotencia dentro do corpo JSON assinado. A assinatura V2 e usada pelo cliente navegador ao enviar commits ao Omega; ela vincula o cabecalho HTTP `Idempotency-Key` ao conteudo assinado e nao altera o protocolo de callback Omega → Alpha Core. Requer:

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

## Verificacao de orfaos para GC do Omega

O Alpha Core expoe `POST /api/v1/armazenamento/gc/verify-orphans`, protegido pelo middleware normal de autenticacao, assinatura Ed25519, validade de nonce e autorizacao. A identidade deve pertencer ao aplicativo `vault` e possuir `omega:gc:verify` ou `admin:*`. O endpoint consulta a colecao `omega_referencias`, que representa apenas os manifestos ativos por conta e arquivo; o log imutavel `commits_omega` nao e usado como conjunto de referencias vivas.

Pedido:

```json
{
  "account_id": "identificador-da-conta",
  "cas_ids": ["<64 caracteres hexadecimais>"]
}
```

O lote aceita de 1 a 256 CAS. A resposta inclui somente os identificadores que aparecem em algum manifesto persistido em `commits_omega` para a conta informada:

```json
{
  "account_id": "identificador-da-conta",
  "referenced_cas_ids": ["<CAS referenciado>"]
}
```

A ausencia de um CAS na resposta significa que o Control Plane nao encontrou referencia logica para aquele CAS nos manifestos ativos. Cada novo commit atualiza a referencia do arquivo de forma monotônica; a colecao e reconstruida a partir do log de commits na inicializacao, respeitando tombstones de exclusao. O Omega ainda precisa verificar leases ativos, commits locais ainda nao entregues e elegibilidade de todos os registros do segmento antes de apagar qualquer arquivo. Se a consulta MongoDB falhar, a rota responde indisponibilidade; o Omega deve cancelar o lote de GC sem excluir dados.

O endpoint de remocao logica `POST /api/v1/armazenamento/referencias/remover` recebe `account_id` e `file_id` e exige `omega:references:manage` ou `admin:*`. Ele grava um tombstone monotônico na colecao `omega_referencias`, sem apagar o historico idempotente em `commits_omega`. Um commit posterior do mesmo arquivo pode reativar sua referencia.

O endpoint e somente de leitura: nao modifica manifestos nem commits. O token de servico emitido pelo provisionamento inclui `omega:gc:verify` e `omega:references:manage`; tokens antigos precisam ser reemitidos depois da atualizacao do Alpha Core.

## Provisionamento da identidade de servico

Antes de habilitar callbacks em producao, o administrador deve:

1. Registrar no Alpha Core a chave publica Ed25519 correspondente a `ALPHA_CORE_SIGNING_SEED_BASE64`, no aplicativo `vault`, usando o identificador definido em `ALPHA_CORE_KEY_ID`.
2. Permitir a versao informada por `ALPHA_CORE_VERSION`.
3. Emitir um JWT de servico para o aplicativo `vault`, com o mesmo `chave_id`, emissor e audiencia do Alpha Core e permissoes `gateway:acessar` e `omega:commit:all`.
4. Configurar no Omega `ALPHA_CORE_TOKEN`, `ALPHA_CORE_KEY_ID`, `ALPHA_CORE_SIGNING_SEED_BASE64`, `ALPHA_CORE_COMMIT_URL`, `ALPHA_CORE_INTROSPECTION_URL` e `OMEGA_PUBLIC_KEYS_JSON`.
5. Manter a chave privada apenas no segredo do servico Omega; registrar somente a chave publica no Alpha Core.

O JWT de servico e a chave privada nao devem ser reutilizados por clientes nem por outros aplicativos. A identidade possui autoridade para registrar commits de qualquer conta e deve ser tratada como credencial privilegiada.

## Testes

A CI valida formatacao, lint e testes unitarios. Tambem executa um teste HTTP de integracao contra o Router real do Alpha Core e um MongoDB descartavel: o teste emite JWT de servico de teste, registra a chave publica no estado, assina o callback com Ed25519, atravessa o middleware de autenticacao/autorizacao, persiste o commit, repete a mesma chave e verifica conflito quando o manifesto muda. O teste de armazenamento separado valida persistencia e indice unico diretamente no MongoDB. A ativacao no ambiente implantado ainda exige credenciais e chave publica provisionadas para o servico real.


## Introspeccao de tokens de cliente

`POST /api/v1/gateway/introspect` recebe o JWT do cliente, aplicativo, versao e identificador da chave. A rota exige identidade de servico `vault` com `omega:auth:validate`. O Alpha Core valida assinatura HS256, emissor, audiencia, expiracao, revogacao, aplicativo, versao permitida e chave cadastrada. A resposta retorna sujeito, aplicativo, chave, permissoes e expiracao; Omega mantem cache local por no maximo 30 segundos.

O segredo HS256 permanece somente no Alpha Core. Omega nao recebe nem armazena esse segredo.

## Emissao do token de servico

`POST /api/v1/privado/armazenamento/servico/token` e uma rota administrativa que exige sessao de fundador confirmada no MongoDB e permissao `identidade:gerenciar`. O corpo recebe `identificador_chave` e `versao_aplicativo`. A rota confirma que a chave publica e a versao estao cadastradas para `vault` em `configuracao_sistema` e emite um JWT de 30 dias com:

- `gateway:acessar`
- `omega:commit:all`
- `omega:auth:validate`
- `omega:gc:verify`
- `omega:references:manage`

A chave publica do servico deve estar previamente registrada no documento `configuracao_sistema` (`_id: "principal"`) nos campos `chaves_aplicativos.vault` e `versoes_aplicativos.vault`. A chave privada correspondente fica somente no ambiente do Omega. O endpoint retorna o JWT uma unica vez; ele nao persiste o valor bruto no MongoDB.

O token e privilegiado porque pode registrar commits de qualquer conta e consultar a validade de tokens de clientes. A chave deve ser exclusiva do processo Omega e rotacionada quando houver suspeita de exposicao.


### Registro da chave publica no MongoDB

No banco definido por `MONGODB_BANCO` (atualmente `Alphacore` na implantacao de producao), colecao `configuracao_sistema`, documento `_id: "principal"`, adicione a chave publica e a versao sem sobrescrever as demais versoes:

```javascript
db.configuracao_sistema.updateOne(
  { _id: "principal" },
  {
    $set: {
      "chaves_aplicativos.vault.<IDENTIFICADOR_CHAVE>": "<CHAVE_PUBLICA_ED25519_BASE64>"
    },
    $addToSet: {
      "versoes_aplicativos.vault": "0.1.0"
    }
  }
)
```

Depois reinicie o Alpha Core para que a configuracao central seja carregada em memoria. Em producao, o nome do banco vem de `MONGODB_BANCO`; nao presuma `KOS`. Use o mesmo valor de `<IDENTIFICADOR_CHAVE>` em `identidades_chaves.identificador`, `chaves_aplicativos.vault.<IDENTIFICADOR_CHAVE>`, `ALPHA_CORE_KEY_ID` e na chamada de emissao do token. A versao inicial do Vault e `0.1.0` e deve constar em `versoes_aplicativos.vault`.

A chave de servico do Omega precisa estar registrada nos dois locais usados pelo Alpha Core: em `identidades_chaves` (para validar a assinatura e controlar revogacao) e em `configuracao_sistema.chaves_aplicativos.vault` (para emitir o JWT de servico). Os dois registros devem conter o mesmo aplicativo, identificador e chave publica. O documento de identidade usa os campos `aplicativo`, `identificador`, `chave_publica`, `estado: "ativa"`, `criada_em`, `revogada_em` e `motivo_revogacao`; `_id` deve ser uma string estavel, por exemplo `vault:<IDENTIFICADOR_CHAVE>`. Nao use os aliases `app_id`, `key_id` ou `public_key` nesse documento, pois nao correspondem ao struct Rust atual.

A semente privada correspondente deve existir somente no segredo `ALPHA_CORE_SIGNING_SEED_BASE64` do servico Omega. Nao reutilize a semente de um cliente web nem a exponha no MongoDB ou no repositorio.


## Canonizacao do manifesto

O campo `manifest_hash` e o BLAKE3 hexadecimal minusculo dos bytes JSON canonicos do manifesto. Omega e Alpha Core convertem o manifesto para uma arvore JSON, ordenam recursivamente as chaves de todos os objetos e preservam a ordem dos arrays antes de serializar sem espacos. O mesmo vetor de manifesto e testado nos dois repositorios. O hash nao deve ser calculado sobre a serializacao original de uma struct Rust, pois a ordem de campos pode diferir da ordem do objeto JSON recebido.

## Validacao automatizada da persistencia

A CI executa um teste de integracao contra um MongoDB descartavel. O teste cria a colecao e o indice unico, confirma a primeira gravacao, confirma a repeticao idempotente e rejeita a reutilizacao da mesma chave com manifesto diferente. O teste HTTP do Omega tambem envia um callback assinado a um receptor local de contrato, que valida a assinatura Ed25519 e o hash canonico recebido.
