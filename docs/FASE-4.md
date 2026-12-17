# Fase 4 — Telemetria Privada e Governanca

## Objetivo

Medir o comportamento operacional do Alpha Core e a atividade observada dos aplicativos K-HUB, sem transformar o backend em um sistema de logs por requisicao e sem disponibilizar telemetria a usuarios comuns.

A coleta e feita no Gateway em memoria. Um processo assincrono agrega os contadores e grava um resumo no MongoDB em intervalos configuraveis. O aplicativo administrativo exclusivo do fundador consulta os endpoints privados.

## Escopo implementado

- Contagem total de requisicoes e RPS medio por intervalo.
- Contagem de requisicoes aceitas, bloqueadas e erros internos.
- Contagem especifica de versoes bloqueadas pelo Gateway (HTTP 426).
- Latencia media, maxima e distribuicao em cinco faixas.
- Metricas por aplicativo, versao e rota normalizada.
- Contagem de contas ativas por intervalo, sem persistir identificadores de conta.
- Contagem por plano quando o JWT informa a claim opcional `plano`.
- Auditoria agregada de acessos privados concedidos e recusas de autenticacao, autorizacao, repeticao, versao e limite.
- Heartbeat autenticado por aplicativo e versao, com estado declarado `operacional` ou `degradado` e validade de 180 segundos.
- Estado privado do servico e verificacao de conectividade MongoDB.
- Persistencia periodica e expiracao TTL dos resumos.
- Acesso administrativo restrito simultaneamente ao aplicativo administrativo, ao sujeito fundador cadastrado e a uma permissao especifica.

## Fluxo de coleta

1. Toda requisicao protegida passa pelo middleware do Gateway.
2. O middleware mede a duracao e registra apenas metodo, rota normalizada, aplicativo cadastrado, versao permitida ou categoria de versao recusada e status HTTP.
3. Depois da autenticacao, o sujeito e o plano sao contabilizados em memoria. O identificador do sujeito nao e gravado no MongoDB.
4. O coletor troca o acumulador ativo por um novo e persiste um unico documento agregado. Se a gravacao falhar, os contadores retirados sao mesclados de volta ao acumulador.
5. O MongoDB remove os resumos apos o periodo de retencao configurado.
6. Cada aplicativo pode enviar heartbeat assinado. O ultimo sinal e atualizado por aplicativo, sem criar um documento para cada requisicao. O aplicativo informa seu proprio estado (`operacional` ou `degradado`); quando nao existe sinal valido nos ultimos 180 segundos, o estado retornado e `sem_sinal`. O Alpha Core nao inspeciona os processos internos do cliente.

A telemetria limita a cardinalidade das dimensoes mantidas em memoria. Rotas com identificadores variaveis sao normalizadas. Corpos, tokens, assinaturas, IPs e identificadores de conta nao sao persistidos pela telemetria.

## Colecoes MongoDB

| Colecao | Conteudo | Retencao |
|---|---|---|
| `telemetria_agregada` | Um resumo por intervalo, com metricas, dimensoes e auditoria agregada | `RETENCAO_TELEMETRIA_DIAS`, padrao 90 dias |
| `aplicativos_heartbeat` | Ultima versao e ultimo sinal de cada aplicativo | TTL de 180 segundos |

Os indices TTL sao criados na inicializacao. O MongoDB executa a remocao TTL de forma assincrona; a expiracao nao e instantanea.

## API

Todas as rotas usam POST, JSON, token Bearer, versao cadastrada, assinatura Ed25519 e permissao `gateway:acessar`. Os corpos de consulta podem ser `{}` ou conter `limite`.

| Metodo | Rota | Permissao adicional | Funcao |
|---|---|---|---|
| POST | `/api/v1/telemetria/heartbeat` | `telemetria:enviar` | Atualiza o heartbeat do aplicativo autenticado; corpo: `{"estado":"operacional"}` ou `{"estado":"degradado"}` |
| POST | `/api/v1/privado/telemetria/resumo` | Fundador + `telemetria:ler` ou `governanca:ler` | Consulta resumos agregados |
| POST | `/api/v1/privado/telemetria/saude` | Fundador + `telemetria:ler` ou `governanca:ler` | Consulta saude do Alpha Core, MongoDB e heartbeats |
| POST | `/api/v1/privado/telemetria/auditoria` | Fundador + `telemetria:ler` ou `governanca:ler` | Consulta recusas e falhas agregadas |

A permissao `admin:*` substitui a permissao adicional, mas nao substitui as verificacoes de aplicativo administrativo e sujeito fundador.

### Restricao do aplicativo fundador

O aplicativo administrativo e identificado por `APLICATIVO_ADMINISTRATIVO`, padrao `alpha-admin`. O claim `app` do token precisa corresponder exatamente a esse identificador. O claim `sub` precisa estar em `SUJEITOS_FUNDADORES`, configurado como uma lista JSON de identificadores de sujeito. O token tambem precisa conter `telemetria:ler`, `governanca:ler` ou `admin:*`.

A lista vazia desabilita o acesso privado; nenhum usuario e autorizado por padrao. O aplicativo administrativo tambem precisa estar cadastrado em `VERSOES_APLICATIVOS` e `CHAVES_PUBLICAS_APLICATIVOS`.

### Planos

O claim `plano` foi adicionado como campo opcional e retrocompativel ao JWT. Tokens antigos continuam validos. Quando a claim estiver ausente, a telemetria contabiliza a categoria `nao_informado`; o sistema nao infere plano por permissao.

## Configuracao

| Variavel | Padrao | Descricao |
|---|---|---|
| `APLICATIVO_ADMINISTRATIVO` | `alpha-admin` | Identificador exclusivo do app administrativo |
| `SUJEITOS_FUNDADORES` | `[]` | Lista JSON de sujeitos autorizados; deve ser configurada no Render |
| `INTERVALO_TELEMETRIA_SEGUNDOS` | `60` | Frequencia de agregacao; minimo 10 segundos |
| `RETENCAO_TELEMETRIA_DIAS` | `90` | Retencao dos resumos; intervalo de 1 a 3650 dias |

## Testes

Os testes unitarios cobrem classificacao de auditoria, normalizacao de rotas, mesclagem de acumuladores e contagem por plano.

O teste de integracao MongoDB e ignorado por padrao. Execute-o somente contra um banco descartavel:

    MONGODB_URI_TESTE="mongodb+srv://..." cargo test --lib telemetria::testes::persiste_resumos_e_heartbeats_no_mongodb -- --ignored

O teste cria um banco temporario com nome aleatorio, valida metricas, bloqueio de versao, planos e heartbeat e remove o banco ao final. Nunca use o banco de producao.

## Criterios de aceite

- [x] Coleta de metricas no Gateway sem persistencia por requisicao.
- [x] Agregacao periodica em memoria e gravacao em lote.
- [x] Contagem de RPS, latencia, sucesso, bloqueio e versao recusada.
- [x] Dimensoes por aplicativo, versao, rota e plano opcional.
- [x] Auditoria agregada sem corpos, tokens, assinaturas, IPs ou sujeitos persistidos.
- [x] Heartbeat autenticado e expiracao de aplicativos sem sinal recente.
- [x] Endpoints privados com verificacao conjunta de aplicativo e sujeito fundador.
- [x] Indices TTL e configuracao documentada.
- [x] Testes unitarios e teste de integracao MongoDB preparado.
- [ ] Executar o teste de integracao contra MongoDB descartavel.
- [ ] Validar variaveis e credenciais do aplicativo administrativo no Render.
- [ ] Confirmar deploy e observar metricas reais em ambiente de execucao.

A implementacao de codigo desta fase nao equivale a validacao operacional. A fase so pode ser declarada integralmente validada depois dos itens pendentes.
