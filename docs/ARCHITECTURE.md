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
| Telemetria Privada | 4 | Metricas agregadas, saude e auditoria |
| Cofre de Identidade | 5 | Identidades, chaves, rotacao e seguranca avancada |

## Limites de responsabilidade

- O cliente mantem os motores de dominio proprios de cada aplicativo.
- O Alpha Core valida e coordena requisicoes, eventos e sincronizacao.
- O Delta Sync armazena alteracoes pequenas e entrega apenas os deltas destinados ao aplicativo solicitante e a conta autenticada.
- O Delta Sync isola dados pelo sujeito autenticado; o cursor de sincronizacao e mantido por cada instalacao e conta e so avanca depois da aplicacao bem-sucedida da pagina.
- O MongoDB Atlas persiste metadados, eventos, deltas e metricas agregadas.
- O aplicativo Android administrativo consome endpoints privados autenticados.
- O website temporario e uma ferramenta de teste, nao um painel publico de telemetria.

## Implantacao e recursos

A arquitetura inicial preve Render Free e MongoDB Atlas Free. Os limites de CPU, memoria, armazenamento, conexoes e disponibilidade devem ser confirmados no momento da implantacao e medidos em testes. Nao sao tratados como garantias permanentes da plataforma.

Os servicos de eventos e sincronizacao reutilizam um unico cliente MongoDB para evitar pools de conexao redundantes.

## Estado

A Fase 0 estabelece a fundacao. As Fases 1 a 5 implementam os modulos funcionais. A implementacao de codigo nao substitui testes de integracao, auditoria ou validacao operacional.
