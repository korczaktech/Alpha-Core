# Chaves públicas e versões autorizadas — Alpha Core

Este arquivo contém apenas material público. Nenhuma semente privada, token ou segredo deve ser armazenado neste repositório.

## Identidade do Alpha Core

- `app_id`: `alpha-core`
- `key_id`: `b8e102f7af1a3575`
- Algoritmo: `Ed25519`
- Chave pública (Base64): `w5GPuk7TPI35V2fHHka0qNIOP/i5vUZN/sXgH9Iu5pY=`
- Versão autorizada no manifesto do projeto: `0.2.0`

A chave privada correspondente é fornecida exclusivamente pelo secret `CHAVE_PRIVADA` no Render. O identificador é validado na inicialização contra a chave pública compilada.

## Fonte de configuração

As chaves públicas e versões autorizadas de todos os aplicativos são compiladas em `src/configuracao.rs`. Elas não são consultadas nem persistidas em MongoDB. Alterações nesses dados devem ser feitas por commit no repositório.

## Segredos no Render

- `CHAVE_PRIVADA`: semente Ed25519 do servidor, em Base64.
- `SEGREDO_JWT`: segredo aleatório do JWT, em Base64, com pelo menos 32 bytes.

Esses valores não devem ser colocados no GitHub, MongoDB, logs ou respostas.
