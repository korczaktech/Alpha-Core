# Login administrativo do Alpha Core

O login do aplicativo administrativo usa a chave privada Ed25519 mantida no dispositivo. Nao existe usuario/senha para esse fluxo. A chave publica, o sujeito fundador, as permissoes e o estado da chave sao consultados no MongoDB `Alphacore`.

## Primeira ativacao

1. Execute localmente `cargo run --release -- gerar-chave-recuperacao`.
2. Guarde a semente privada Ed25519 em armazenamento seguro do dispositivo.
3. Use uma credencial de recuperacao de uso unico em `POST /api/v1/identidades/recuperar-fundador`, enviando a chave publica e o identificador da nova chave.
4. A recuperacao vincula a chave ao sujeito fundador, revoga as chaves e sessoes administrativas anteriores e devolve o primeiro JWT.

A semente privada nunca e enviada ao Alpha Core nem gravada no MongoDB.

## Login normal

Endpoint: `POST /api/v1/identidades/login`

Cabecalhos obrigatorios:

| Cabecalho | Conteudo |
|---|---|
| `Content-Type` | `application/json` |
| `x-aplicativo` | `alpha-admin` |
| `x-versao-aplicativo` | Versao ativa cadastrada em `configuracao_sistema` |
| `x-chave-id` | Identificador da chave Ed25519 vinculada ao fundador |
| `x-data-assinatura` | Horario Unix em segundos |
| `x-nonce` | Valor aleatorio unico, de 16 a 128 caracteres ASCII alfanumericos, `-` ou `_` |
| `x-versao-assinatura` | `1` |
| `x-assinatura` | Assinatura Ed25519 em Base64 |

Corpo JSON:

```json
{}
```

O campo opcional `sujeito_fundador` pode ser informado quando necessario, mas precisa corresponder ao proprietario da chave registrado no MongoDB. O servidor nao aceita que uma chave administrativa autentique outro sujeito.

A assinatura e calculada sobre os bytes UTF-8 desta mensagem canonica, com uma quebra de linha entre cada campo:

```text
ALPHA-CORE-REQUEST-V1
POST
/api/v1/identidades/login
<aplicativo>
<versao>
<identificador_chave>
<data_unix>
<nonce>
<SHA256 do token vazio>
<SHA256 do corpo JSON bruto>
```

O hash do token vazio e SHA-256 de uma sequencia de bytes vazia. O hash do corpo e calculado sobre os bytes exatos enviados; nao reserialize o JSON depois de assinar. A assinatura Ed25519 resultante e codificada em Base64 no cabecalho `x-assinatura`.

O timestamp precisa estar dentro da tolerancia configurada no MongoDB. O nonce e registrado atomicamente em `identidades_nonces` e nao pode ser reutilizado. O login tambem possui limites por IP e por chave.

## Resposta e sessao

Em caso de sucesso, a resposta inclui:

- sujeito fundador;
- aplicativo e versao;
- identificador da chave;
- JWT administrativo;
- horario de expiracao Unix.

O JWT tem validade de uma hora. O dispositivo guarda o token e o envia nas requisicoes protegidas como `Authorization: Bearer <JWT>`. Cada requisicao protegida tambem precisa de assinatura Ed25519, usando a mesma versao de protocolo e incluindo o hash do JWT no conteudo canonico.

O MongoDB nunca recebe o JWT bruto. A colecao `identidades_sessoes` guarda somente o hash SHA-256 do token, `jti`, sujeito, aplicativo, identificador da chave, estado e expiracao. O indice TTL remove sessoes expiradas; a revogacao altera o estado e registra o `jti` na colecao de tokens revogados.

## Recuperacao e revogacao

Se a chave privada for perdida ou comprometida, use uma nova credencial de recuperacao de uso unico e gere um novo par Ed25519. A recuperacao revoga as chaves e sessoes administrativas anteriores. Nunca envie a semente privada, o JWT bruto ou a credencial de recuperacao por chat, issue ou log.
