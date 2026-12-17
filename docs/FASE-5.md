# Fase 5 — Cofre de Identidade e Consolidacao de Seguranca

## Objetivo

Consolidar os cinco modulos do Alpha Core com identidade verificavel, ciclo de vida de chaves, revogacao de credenciais, assinaturas nos dois sentidos, isolamento por conta, politica Zero Trust, preparacao criptografica pos-quantica, falhas seguras e limites operacionais controlados.

A Fase 5 nao habilita algoritmos pos-quanticos experimentais. Ela versiona o protocolo, separa dominios de assinatura e explicita os pontos de extensao para uma migracao futura.

## Cofre de Identidade

O MongoDB mantem tres colecoes:

| Colecao | Conteudo | Regra |
|---|---|---|
| `identidades_chaves` | Chaves publicas Ed25519 por aplicativo e instalacao | Identificador unico por aplicativo; estado ativo ou revogado |
| `identidades_tokens_revogados` | Identificadores JWT revogados | Expiracao automatica por TTL |
| `identidades_nonces` | Hashes de nonces ja utilizados | Unicidade atomica e expiracao por TTL |

As chaves presentes em `CHAVES_PUBLICAS_APLICATIVOS` sao importadas na inicializacao somente quando ainda nao existem. Uma chave revogada nunca e reativada automaticamente. Divergencia entre uma chave persistida e a chave declarada na configuracao interrompe a inicializacao, evitando substituicao silenciosa.

A chave privada permanece no dispositivo ou ambiente de origem. O servidor recebe apenas a chave publica.

## Ciclo de vida e rotacao

1. Cada aplicativo e instalacao possui um identificador `chave_id` proprio.
2. A chave publica nova e cadastrada sem remover a chave antiga.
3. O aplicativo atualiza o token para usar o novo `chave_id` e valida uma requisicao assinada.
4. A chave antiga e revogada somente depois da validacao da nova.
5. Identificadores de chave nao podem ser reutilizados.
6. Revogacao passa a valer na verificacao seguinte; o Gateway consulta o estado persistido e falha fechado quando o Cofre esta indisponivel.

A rotacao e feita sem janela de indisponibilidade, mantendo as duas chaves ativas durante a transicao.

## Endpoints de identidade

Todas as rotas de gestao exigem assinatura Ed25519, token valido, versao permitida, nonce inedito, aplicativo administrativo, sujeito fundador e permissao `identidade:gerenciar` ou `admin:*`.

| Metodo | Rota | Funcao |
|---|---|---|
| POST | `/api/v1/privado/identidades/chaves/registrar` | Cadastra chave publica para aplicativo existente |
| POST | `/api/v1/privado/identidades/chaves/revogar` | Revoga uma chave ativa |
| POST | `/api/v1/privado/identidades/chaves/consultar` | Consulta chaves ativas e revogadas |
| POST | `/api/v1/privado/identidades/tokens/revogar` | Revoga JWT por identificador `jti`; a revogacao e retida por ate 365 dias |
| GET | `/api/v1/identidades/chave-servidor` | Publica a chave publica Ed25519 do servidor |
| GET | `/api/v1/identidades/criptografia` | Publica o perfil criptografico e a preparacao pos-quantica |

Exemplo de cadastro:

```json
{
  "aplicativo": "acta",
  "identificador": "instalacao-02",
  "chave_publica": "BASE64_DA_CHAVE_PUBLICA_ED25519"
}
```

Exemplo de revogacao de chave:

```json
{
  "aplicativo": "acta",
  "identificador": "instalacao-01",
  "motivo": "rotacao concluida"
}
```

Exemplo de revogacao de token:

```json
{
  "identificador_token": "JTI_UNICO_DO_TOKEN"
}
```

Tokens destinados a revogacao precisam incluir o claim JWT `jti`, unico e com 16 a 128 caracteres. A validade maxima aceita para JWT e 365 dias, e cada revogacao e retida por 365 dias para impedir reativacao prematura. Tokens antigos sem `jti` continuam validos, mas nao podem ser revogados individualmente; devem expirar naturalmente ou ser invalidados pela rotacao de credenciais.

## Assinaturas nos dois sentidos

### Aplicativo para servidor

As requisicoes usam Ed25519, JWT, identificador de chave, data, nonce e hash SHA-256 do corpo. O conteudo canonico inclui o dominio `ALPHA-CORE-REQUEST-V1`, metodo, caminho e query, aplicativo, versao, identificador da chave, data, nonce, hash do token e hash do corpo.

Clientes novos enviam `x-versao-assinatura: 1`. Para evitar indisponibilidade durante a migracao, a versao sem cabecalho continua usando o formato anterior quando `ACEITAR_ASSINATURA_LEGADA=true`. Depois que todos os clientes K-HUB migrarem, defina essa variavel como `false`; requisicoes antigas passam a receber HTTP 426.

### Servidor para aplicativo

Quando `CHAVE_PRIVADA_SERVIDOR` esta configurada, todas as respostas das rotas protegidas recebem:

- `x-assinatura-servidor`
- `x-chave-servidor-id`
- `x-algoritmo-servidor: Ed25519`\n- `x-versao-assinatura-servidor: 1`

A assinatura cobre o dominio `ALPHA-CORE-RESPONSE-V1`, algoritmo, identificador da chave, metodo, caminho e query, status HTTP, nonce da requisicao e hash SHA-256 do corpo. O cliente obtem a chave publica em `/api/v1/identidades/chave-servidor` e deve validar a assinatura antes de aceitar a resposta.

As respostas incluem `x-versao-assinatura-servidor: 1`. A chave privada do servidor e uma semente Ed25519 de 32 bytes em Base64. Ela deve ser configurada como segredo no ambiente de execucao, nunca no repositorio.

## Isolamento por conta

Eventos e deltas sao vinculados ao sujeito autenticado:

- A publicacao de evento grava o sujeito de origem.
- A retirada, confirmacao, falha e repeticao de entregas filtram simultaneamente aplicativo e sujeito.
- A idempotencia dos eventos inclui o sujeito.
- O Delta Sync mantem o isolamento por sujeito, aplicativo destinatario e recurso.
- Uma conta nao consegue consultar, confirmar ou consumir entregas pertencentes a outra conta.

Na migracao, entregas antigas sem o campo `sujeito` deixam de ser consultaveis pela API. Elas expiram pelo TTL existente. O indice de idempotencia anterior e substituido pelo indice composto que inclui o sujeito.

## Zero Trust e falhas

Cada requisicao protegida e validada independentemente. O Gateway verifica aplicativo, versao, token, permissao, correspondencia de chave, assinatura, data, nonce e limites. O nonce e persistido com identificador derivado por SHA-256, permitindo deteccao atomica de repeticao entre instancias.

Se MongoDB ou o Cofre de Identidade nao puder validar uma chave, revogacao ou nonce, a requisicao e recusada com erro de disponibilidade. O sistema nao aceita uma assinatura sem consultar o estado atual da chave.

Os endpoints privados continuam exigindo simultaneamente aplicativo administrativo, sujeito fundador e permissao especifica. O perfil publico de criptografia nao expoe dados administrativos.

## Recursos e desempenho

- O processo usa o runtime Tokio de uma thread para reduzir consumo fixo de memoria no plano gratuito.
- Um unico cliente MongoDB e compartilhado pelos cinco modulos.
- O pool MongoDB tem maximo de 10 conexoes, minimo zero, timeout de conexao e selecao de servidor de 10 segundos e descarte de conexoes ociosas apos 60 segundos.
- O limitador local possui limite maximo de 20.000 identificadores em memoria e limpeza de janelas expiradas.
- Nonces sao persistidos por hash no MongoDB, com indice TTL, para evitar crescimento permanente de memoria e replay entre instancias.
- Corpos de requisicao sao limitados a 1 MiB. Respostas protegidas destinadas a assinatura sao limitadas a 8 MiB.
- Os testes automatizados verificam concorrencia do limitador e o teto de identificadores. Testes de carga sustentada no Render continuam sendo uma validacao operacional.

Os limites foram escolhidos como configuracao inicial conservadora, nao como garantia de capacidade. O plano Render Free e o cluster MongoDB devem ser medidos sob carga real antes de definir capacidade de producao.

## Preparacao pos-quantica

O perfil criptografico identifica:

- Protocolo de assinatura versionado.
- Ed25519 como algoritmo atualmente habilitado.
- SHA-256 para resumo de token e corpo.
- Separacao de dominio entre requisicoes e respostas.
- ML-DSA-65 como algoritmo futuro previsto para avaliacao.

ML-DSA-65 nao esta implementado nem habilitado. A migracao real exigira biblioteca auditada, formatos interoperaveis, estrategia de chaves hibridas, testes de desempenho e atualizacao coordenada dos clientes. O Alpha Core nao anuncia resistencia pos-quantica atual.

## Configuracao

| Variavel | Obrigatoria | Descricao |
|---|---|---|
| `IDENTIFICADOR_CHAVE_SERVIDOR` | Nao | Identificador publico da chave de assinatura do servidor; padrao `alpha-core-01` |\n| `ACEITAR_ASSINATURA_LEGADA` | Nao | Padrao `true` durante migracao; defina `false` depois que todos os clientes enviarem versao 1 |
| `CHAVE_PRIVADA_SERVIDOR` | Para assinar respostas | Semente Ed25519 de 32 bytes codificada em Base64 |

Geracao de chave em ambiente seguro:

```bash
openssl genpkey -algorithm ED25519 -out servidor-privada.pem
openssl pkey -in servidor-privada.pem -pubout -outform DER | tail -c 32 | base64 -w 0
openssl pkey -in servidor-privada.pem -outform DER | tail -c 32 | base64 -w 0
```

O segundo comando imprime a chave publica. O terceiro imprime a semente privada que deve ser armazenada somente no gerenciador de segredos do Render. Nao envie a chave privada ao GitHub, a aplicativos clientes ou ao chat.

## Testes

- Testes unitarios de identificadores, formato de chave e perfil criptografico.
- Testes de assinatura de requisicao e resposta e separacao de dominio.
- Teste de integracao MongoDB para rotacao, revogacao, nonce distribuido e inventario de chaves.
- Teste de integracao MongoDB para isolamento de entregas e idempotencia entre contas.
- CI executa formatacao, Clippy, testes nao ignorados e compilacao release.
- Testes MongoDB sao ignorados por padrao e devem ser executados apenas em banco descartavel.

Comando de integracao:

```bash
MONGODB_URI_TESTE="SUA_URI_DE_TESTE" cargo test --workspace --all-targets --all-features -- --ignored
```

## Criterios de aceite

- [x] Cofre persistente de chaves publicas por aplicativo e instalacao.
- [x] Importacao inicial sem reativar chaves revogadas.
- [x] Cadastro, consulta e revogacao de chaves.
- [x] Rotacao com coexistencia de chaves.
- [x] Revogacao de JWT por `jti` e expiracao TTL.
- [x] Nonces atomicos e distribuidos com expiracao TTL.
- [x] Assinatura Ed25519 de requisicoes e respostas com dominios separados.
- [x] Endpoint publico de chave do servidor e perfil criptografico.
- [x] Isolamento de eventos por sujeito, inclusive recebimento e confirmacao.
- [x] Isolamento de Delta Sync por sujeito.
- [x] Endpoints de identidade restritos a fundador e permissao especifica.
- [x] Falha fechada quando o Cofre de Identidade esta indisponivel.
- [x] Documentacao de compatibilidade, rotacao, configuracao e preparacao pos-quantica.
- [ ] Configurar a chave privada do servidor no Render e validar assinatura de resposta em producao.
- [ ] Migrar os clientes K-HUB para `x-versao-assinatura: 1` e verificacao de resposta; depois desabilitar `ACEITAR_ASSINATURA_LEGADA`.
- [ ] Executar os testes de integracao em MongoDB descartavel.
- [ ] Executar testes de carga no ambiente de hospedagem e registrar CPU, memoria, latencia e limites.

A implementacao de codigo e a validacao operacional sao etapas diferentes. A Fase 5 somente fica integralmente validada depois dos itens externos pendentes.
