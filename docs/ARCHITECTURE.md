# Arquitetura inicial — Alpha Core

## Principios

1. O Alpha Core e implementado em Rust.
2. Os aplicativos K-HUB nao estabelecem comunicacao direta entre si.
3. Eventos, autorizacao e sincronizacao passam pelo Alpha Core.
4. O backend coordena operacoes e metadados; nao renderiza documentos nem calcula planilhas.
5. Arquivos binarios pesados nao devem ser armazenados no MongoDB.
6. Endpoints administrativos e telemetria privada sao isolados das APIs publicas.
7. Segredos nunca sao armazenados no codigo-fonte ou em arquivos versionados.
8. Os aplicativos mantem seus motores de dominio e cursores locais.

## Modulos

| Modulo | Fase | Responsabilidade |
|---|---:|---|
| Porteiro / Gateway | 1 | Entrada HTTP, validacao, autenticacao, autorizacao, rate limit e politica de versoes |
| Roteador de Eventos | 2 | Publicacao, inscricao, persistencia e entrega de eventos |
| Delta Sync | 3 | Inscricoes de recursos, armazenamento de alteracoes leves, cursores e consulta incremental |
| Telemetria Privada | 4 | Metricas agregadas, heartbeat, saude e auditoria privada |
| Cofre de Identidade | 5 | Identidades, chaves, rotacao, revogacao, assinatura bidirecional e seguranca avancada |

## Limites de responsabilidade

- O cliente mantem os motores de dominio proprios de cada aplicativo.
- O Alpha Core valida e coordena requisicoes, eventos e sincronizacao.
- O Delta Sync armazena alteracoes pequenas e entrega apenas os deltas destinados ao aplicativo solicitante e a conta autenticada.\n- O Barramento de Eventos vincula cada entrega ao sujeito autenticado; retirada, confirmacao e falha verificam aplicativo e sujeito.\n- O Cofre de Identidade mantem chaves publicas por aplicativo e instalacao, revogacao de tokens e nonces de uso unico no MongoDB.\n- As assinaturas de requisicao e resposta usam Ed25519, SHA-256 e dominios versionados distintos.\n- A preparacao pos-quantica e arquitetural; ML-DSA-65 nao esta habilitado nem implementado.
- O Delta Sync isola dados pelo sujeito autenticado; o cursor de sincronizacao e mantido por cada instalacao e conta e so avanca depois da aplicacao bem-sucedida da pagina.
- O MongoDB Atlas persiste metadados, eventos, deltas e metricas agregadas em lotes com expiracao TTL.
- A telemetria nao persiste corpos, tokens, assinaturas, IPs ou identificadores de conta; a auditoria de seguranca e agregada por intervalo.
- Os endpoints de telemetria privada exigem simultaneamente o aplicativo administrativo configurado, um sujeito fundador autorizado e permissao especifica.
- O heartbeat indica atividade recente informada pelo proprio aplicativo; nao substitui monitoramento externo nem prova a saude interna de seus motores.
- O aplicativo Android administrativo consome endpoints privados autenticados.
- O website temporario e uma ferramenta de teste, nao um painel publico de telemetria.

## Implantacao e recursos

A arquitetura inicial preve Render Free e MongoDB Atlas Free. Os limites de CPU, memoria, armazenamento, conexoes e disponibilidade devem ser confirmados no momento da implantacao e medidos em testes. Nao sao tratados como garantias permanentes da plataforma.

Os cinco modulos reutilizam um unico cliente MongoDB. O pool e limitado a 10 conexoes, com timeouts de 10 segundos e descarte de conexoes ociosas apos 60 segundos. O runtime Tokio usa uma thread para reduzir memoria fixa no plano gratuito. Os limitadores locais mantem no maximo 20.000 identificadores; a deteccao de replay e distribuida pelo MongoDB.

## Estado

A Fase 0 estabelece a fundacao. As Fases 1 a 5 implementam os modulos funcionais. A implementacao de codigo nao substitui testes de integracao, auditoria ou validacao operacional.
