# Fase 3 — Delta Sync e Sincronizacao Incremental

## Objetivo

Permitir que os aplicativos do K-HUB recebam somente alteracoes de recursos desde o ultimo cursor confirmado pelo proprio cliente. O Alpha Core armazena metadados e deltas pequenos; nao recebe nem distribui arquivos completos.

## Armazenamento

O banco configurado em MONGODB_BANCO utiliza duas colecoes:

- deltas: registro imutavel de cada alteracao, com origem, destinos autorizados, recurso, identificador do recurso, operacao, versao, dados leves, data de criacao e expiracao.
- inscricoes_sincronizacao: recursos que cada aplicativo deseja acompanhar.

Os indices cobrem idempotencia por conta e origem, consulta por destinatario, conta e cursor, expiracao TTL e unicidade das inscricoes por aplicativo e recurso. O servico reutiliza o mesmo cliente MongoDB da Fase 2 para evitar pools de conexao duplicados.

## Autorizacao

Todas as rotas passam pelo Gateway da Fase 1. O token precisa conter sincronizacao:acessar ou admin:*.

A origem e a conta (sujeito) sao obtidas exclusivamente da identidade validada pelo Gateway. O cliente nao pode publicar em nome de outro aplicativo ou conta. Um aplicativo recebe somente deltas cuja lista de destinos contenha seu proprio identificador e cujo sujeito corresponda a conta autenticada. A origem nunca recebe a propria alteracao. Isso impede que uma conta receba alteracoes de outra conta que use o mesmo aplicativo.

## Rotas

| Metodo | Rota | Funcao |
|---|---|---|
| POST | /api/v1/sincronizacao/inscricoes | Substitui os recursos acompanhados pelo aplicativo |
| POST | /api/v1/sincronizacao/deltas | Publica uma alteracao leve |
| POST | /api/v1/sincronizacao/consultar | Consulta uma pagina de alteracoes posteriores ao cursor |

## Inscricoes

Corpo:

    {
      "recursos": ["acta.tarefa", "chrona.evento"]
    }

A lista substitui as inscricoes anteriores do aplicativo. Uma lista vazia desativa todas. Sao aceitos ate 50 recursos por chamada. Os nomes aceitam letras ASCII, numeros, ponto, hifen e sublinhado, com ate 128 caracteres.

## Publicacao de delta

Corpo:

    {
      "recurso": "acta.tarefa",
      "recurso_id": "tarefa-123",
      "operacao": "atualizado",
      "versao": 4,
      "dados": {
        "titulo": "Revisar contrato",
        "concluida": false
      },
      "destinatario": null,
      "chave_idempotencia": "acta-tarefa-123-v4",
      "validade_segundos": 2592000
    }

Operacoes aceitas: criado, atualizado e removido. A versao precisa ser maior que zero. O objeto dados nao pode ser nulo e seu JSON serializado nao pode ultrapassar 24 KiB. O cliente deve enviar somente campos alterados e metadados necessarios para aplicar a mudanca; nao deve enviar arquivos, anexos ou documentos completos.

O destinatario e opcional. Quando omitido, a alteracao e encaminhada a todos os aplicativos inscritos no recurso. Quando informado, somente esse aplicativo pode receber a alteracao, desde que esteja inscrito. O aplicativo de origem e sempre excluido.

A chave de idempotencia e unica por conta e origem. Repetir uma publicacao retorna o identificador do delta original, sem criar uma segunda alteracao. A validade padrao e de 30 dias e o valor aceito e limitado entre 60 segundos e 30 dias.

## Consulta incremental e cursores

Corpo:

    {
      "cursor": "675a2d7f1a4e2c6b8d9f0123",
      "limite": 50
    }

Na primeira consulta, cursor pode ser null ou omitido. O limite padrao e 50 e o maximo e 100. O servidor filtra pelo aplicativo destinatario e pela conta autenticada e retorna deltas em ordem crescente de identificador, o cursor anterior, o proximo cursor e o indicador mais_dados.

O cursor e o identificador BSON ObjectId do ultimo delta entregue. Cada instalacao do aplicativo deve manter seu proprio cursor localmente. O cliente so deve persistir o proximo_cursor depois de aplicar com sucesso todos os deltas daquela pagina. Se a aplicacao falhar, deve repetir a consulta usando o cursor anterior. Isso torna a leitura repetivel e evita avancar o cursor antes de aplicar as alteracoes.

Quando mais_dados for true, o cliente deve consultar a proxima pagina usando proximo_cursor. Quando a pagina vier vazia, proximo_cursor sera null; o cliente deve conservar o ultimo cursor que ja havia confirmado. O Alpha Core nao avanca o cursor por conta propria e nao compartilha o cursor entre dispositivos ou contas.

## Retencao e limites

- Os deltas sao persistidos no MongoDB Atlas e nao dependem da memoria do processo.
- A expiracao padrao e de 30 dias, aplicada por indice TTL. O MongoDB pode executar a limpeza com atraso operacional.
- Cada delta aceita no maximo 24 KiB de dados serializados.
- Cada consulta retorna no maximo 100 deltas.
- Cada aplicativo pode registrar ate 50 recursos.
- A consulta usa indice por destino e cursor; nao carrega deltas de outros aplicativos para a resposta.
- Os cursores sao locais por instalacao e conta. Perder o cursor exige uma sincronizacao completa feita pelo proprio aplicativo a partir de sua fonte de dados; o Delta Sync nao substitui snapshots iniciais.
- O ObjectId ordena os deltas para paginacao. Essa ordem nao representa uma garantia de ordenacao de negocio entre publicacoes concorrentes de varias instancias. Os aplicativos devem validar a versao do recurso antes de aplicar uma alteracao.

## Codigos HTTP

| Codigo | Significado |
|---|---|
| 200 | Operacao concluida |
| 400 | Dados, operacao ou cursor invalidos |
| 401 | Token ou assinatura recusada |
| 403 | Permissao insuficiente |
| 409 | Requisicao repetida, quando detectada pelo Gateway |
| 413 | Corpo acima do limite |
| 426 | Versao do aplicativo bloqueada |
| 429 | Limite de requisicoes atingido |
| 503 | Servico ou banco indisponivel |

## Teste de integracao no MongoDB

O repositorio inclui um teste de integracao ignorado por padrao para evitar acesso acidental a bancos reais. Execute-o somente com uma URI de banco descartavel:

    MONGODB_URI_TESTE="mongodb+srv://..." cargo test --lib sincronizacao::testes_integracao::sincronizacao_isola_contas_e_pagina_deltas -- --ignored

O teste cria um banco temporario com nome aleatorio, valida inscricao, idempotencia, paginacao e isolamento por conta/aplicativo e remove o banco ao terminar. A URI deve apontar para um cluster de testes com permissao para criar e excluir bancos. Nunca use o banco de producao.

## Criterios de aceite

- Conexao com MongoDB Atlas usando o cliente compartilhado com a Fase 2.
- Criacao automatica das colecoes e indices.
- Inscricao e substituicao de recursos por aplicativo.
- Publicacao de deltas pequenos com origem autenticada.
- Distribuicao somente aos aplicativos inscritos e autorizados.
- Idempotencia por origem e chave.
- Consulta incremental por cursor e pagina limitada.
- Isolamento entre aplicativos.
- Retencao TTL.
- Rejeicao de dados acima do limite e cursores invalidos.
- Testes automatizados de validacao, cursores e regras de operacao.
- CI concluida e testes de integracao executados no MongoDB Atlas.

A implementacao de codigo da fase nao equivale a validacao operacional. A fase so deve ser marcada como validada depois que a CI e os testes de integracao no Atlas confirmarem os criterios acima.
