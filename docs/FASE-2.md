# Fase 2 — Roteador de Eventos e Barramento

## Objetivo

Permitir que os aplicativos do K-HUB publiquem e recebam eventos exclusivamente pelo Alpha Core, com persistencia no MongoDB Atlas e controle de entrega por destinatario.

## Armazenamento

O banco configurado em MONGODB_BANCO utiliza duas colecoes:

- eventos: uma entrega independente por aplicativo destinatario.
- inscricoes_eventos: tipos de evento aceitos por cada aplicativo.

Os indices garantem unicidade da chave de idempotencia por origem, destinatario e chave, aceleram a leitura das filas e permitem a expiracao automatica dos documentos.

## Autorizacao

Todas as rotas desta fase passam pelo Gateway da Fase 1. Alem das permissoes gerais do Gateway, o token precisa conter eventos:acessar ou admin:*.

O aplicativo de origem e o destinatario sao identificados pelo token validado. O cliente nao pode publicar em nome de outro aplicativo nem confirmar entregas destinadas a terceiros.

## Rotas

| Metodo | Rota | Funcao |
|---|---|---|
| POST | /api/v1/eventos/inscricoes | Substitui as inscricoes ativas do aplicativo |
| POST | /api/v1/eventos | Publica um evento e cria entregas para os inscritos |
| POST | /api/v1/eventos/receber | Retira eventos disponiveis para o aplicativo |
| POST | /api/v1/eventos/{id}/confirmar | Confirma uma entrega |
| POST | /api/v1/eventos/{id}/falhar | Registra falha e agenda nova tentativa |

## Inscricoes

Corpo:

    {
      "tipos": ["vault.arquivo_criado", "acta.tarefa_atualizada"]
    }

A lista enviada substitui as inscricoes anteriores do aplicativo. Uma lista vazia desativa todas as inscricoes. Sao aceitos ate 50 tipos por chamada.

Os tipos aceitam letras, numeros, ponto, hifen e sublinhado, com ate 100 caracteres.

## Publicacao

Corpo:

    {
      "tipo": "vault.arquivo_criado",
      "dados": {
        "arquivo_id": "arquivo-123"
      },
      "destinatario": null,
      "chave_idempotencia": "operacao-2026-0001",
      "validade_segundos": 604800
    }

O campo destinatario e opcional. Quando omitido, o evento e distribuido aos aplicativos inscritos no tipo. Quando informado, somente o aplicativo inscrito correspondente recebe a entrega. O aplicativo de origem nao recebe a propria publicacao.

A validade padrao e de sete dias. O valor aceito e limitado entre 60 segundos e 30 dias.

A chave de idempotencia evita a criacao duplicada da mesma entrega para a mesma origem e destinatario.

Corpo para retirada de entregas:\n\n    {\n      "limite": 10\n    }\n\n## Entrega e confirmacao

A leitura reserva atomicamente uma entrega por ate 60 segundos. Se o aplicativo nao confirmar, a entrega volta a ficar disponivel quando a reserva expirar.

A confirmacao altera o estado para entregue. O identificador da entrega e exclusivo do destinatario e nao pode ser confirmado por outro aplicativo.

Falhas geram novas tentativas com espera crescente. Depois de oito tentativas, a entrega passa ao estado falhou. A expiracao e aplicada por indice TTL do MongoDB.

## Estados

- pendente: aguardando retirada.
- em_entrega: reservada temporariamente para um aplicativo.
- entregue: confirmada pelo destinatario.
- falhou: limite de tentativas atingido.

## Codigos HTTP

| Codigo | Significado |
|---|---|
| 200 | Operacao concluida |
| 400 | Dados ou parametros invalidos |
| 401 | Token ou assinatura recusada |
| 403 | Permissao insuficiente |
| 404 | Entrega inexistente ou pertencente a outro aplicativo |
| 409 | Requisicao repetida, quando detectada pelo Gateway |
| 413 | Corpo acima do limite |
| 426 | Versao do aplicativo bloqueada |
| 429 | Limite de requisicoes atingido |
| 503 | Barramento ou banco indisponivel |

## Limites operacionais

- A fila e persistida no MongoDB Atlas, nao depende da memoria do processo.
- A retirada de entregas usa atualizacao atomica para impedir que duas instancias reservem a mesma entrega ao mesmo tempo.
- As tentativas sao limitadas a oito por entrega.
- A reserva de entrega dura 60 segundos.
- A expiracao dos documentos e executada pelo mecanismo TTL do MongoDB e pode ocorrer com atraso operacional.
- O sistema entrega cada evento separadamente a cada aplicativo inscrito.
- A ordem de retirada prioriza os eventos mais antigos, mas nao representa uma garantia global de ordenacao entre varias instancias.
- A idempotencia e aplicada por origem, destinatario e chave fornecida pelo aplicativo.
- O MongoDB precisa estar acessivel pela rede do Render e a URI deve permanecer em segredo.

## Criterios de aceite

- Conexao com MongoDB Atlas usando URI protegida.
- Criacao automatica das colecoes e indices necessarios.
- Inscricao e substituicao de inscricoes por aplicativo.
- Publicacao e distribuicao somente aos destinatarios inscritos.
- Persistencia dos eventos mesmo apos reinicio do processo.
- Prevencao de duplicidade por chave de idempotencia.
- Retirada atomica e confirmacao por destinatario.
- Reagendamento de falhas e encerramento apos oito tentativas.
- Expiracao automatica por TTL.
- Rejeicao de chamadas sem permissao eventos:acessar.
- Testes automatizados, CI e validacao no MongoDB Atlas.

A fase so deve ser marcada como validada depois da CI e dos testes de integracao no Atlas confirmarem os criterios acima.
